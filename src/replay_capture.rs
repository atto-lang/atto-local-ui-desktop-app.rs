//! Unix-only durable replay consumer. The checkpoint and actual received event
//! are one SQLite transaction. stdout is not an acknowledgement channel.
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde::Deserialize;
use serde_json::Value;
use std::{fs::{self, File, OpenOptions}, os::unix::fs::{MetadataExt, OpenOptionsExt}, path::Path, time::Duration};
use uuid::Uuid;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
const APP_ID: i64 = 1096045635;
pub const MAX_FRAME: usize = 65_536;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Cursor { epoch: Uuid, after: i64 }

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Welcome {
    #[serde(rename="type")]
    kind: String,
    protocol: u8,
    incarnation: String,
    after: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Event {
    incarnation: String,
    id: String,
    record: Value,
}
#[derive(Deserialize)]
#[serde(tag="type", rename_all="snake_case", deny_unknown_fields)]
enum Control {
    Heartbeat { incarnation: String },
    ProcessSnapshot { incarnation: String, rows: Vec<Value>, truncated: bool },
}

fn epoch(text: &str) -> Result<Uuid> {
    let value = Uuid::parse_str(text)?;
    if value.is_nil() || value.simple().to_string() != text { return Err("invalid replay incarnation".into()); }
    Ok(value)
}
fn number(text: &str) -> Result<i64> {
    let value = text.parse::<i64>()?;
    if value < 0 || value.to_string() != text { return Err("noncanonical replay cursor".into()); }
    Ok(value)
}
fn state(conn: &Connection) -> Result<Option<Cursor>> {
    let raw: Option<(String, i64)> = conn.query_row(
        "SELECT incarnation,after_id FROM capture_state WHERE singleton=1", [],
        |row| Ok((row.get(0)?,row.get(1)?))).optional()?;
    match raw {
        Some((e,after)) if after >= 0 => Ok(Some(Cursor{epoch:epoch(&e)?,after})),
        Some(_) => Err("invalid stored cursor".into()),
        None => Ok(None),
    }
}

pub struct Capture {
    conn: Connection,
    // Declare after conn: close SQLite before releasing the writer lease.
    _lease: File,
    requested: Option<Cursor>,
    session: Option<Cursor>,
}

impl Capture {
    pub fn open(path: &Path) -> Result<Self> {
        let (path, lease) = crate::endpoint::acquire_database_lease(path)?;
        match fs::symlink_metadata(&path) {
            Ok(_) => {},
            Err(e) if e.kind()==std::io::ErrorKind::NotFound => {
                OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path)?;
            }
            Err(e) => return Err(e.into()),
        }
        let m=fs::symlink_metadata(&path)?;
        if !m.is_file() || m.uid()!=unsafe { libc::geteuid() } || m.nlink()!=1 || m.mode()&0o077!=0 {
            return Err("capture database must be a private owned regular single-link file".into());
        }
        let mut conn=Connection::open_with_flags(&path,OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        conn.busy_timeout(Duration::from_millis(250))?;
        conn.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON;")?;
        {
            let tx=conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let app:i64=tx.query_row("PRAGMA application_id",[],|r|r.get(0))?;
            if app==0 {
                let objects:i64=tx.query_row("SELECT count(*) FROM sqlite_schema WHERE name NOT LIKE 'sqlite_%'",[],|r|r.get(0))?;
                if objects!=0 { return Err("not a dedicated replay capture database".into()); }
                tx.execute_batch("PRAGMA application_id=1096045635;
                    CREATE TABLE capture_epochs(incarnation TEXT PRIMARY KEY);
                    CREATE TABLE capture_state(singleton INTEGER PRIMARY KEY CHECK(singleton=1),
                        incarnation TEXT NOT NULL REFERENCES capture_epochs(incarnation),after_id INTEGER NOT NULL CHECK(after_id>=0));
                    CREATE TABLE capture_events(incarnation TEXT NOT NULL REFERENCES capture_epochs(incarnation),
                        id INTEGER NOT NULL CHECK(id>0),body TEXT NOT NULL,PRIMARY KEY(incarnation,id));")?;
            } else if app!=APP_ID { return Err("not a dedicated replay capture database".into()); }
            tx.commit()?;
        }
        let requested=state(&conn)?;
        Ok(Self{conn,_lease:lease,requested,session:None})
    }

    /// Start a new connection while retaining the same SQLite handle and lease.
    /// Only a committed prefix may be requested, even after a partial frame.
    pub fn prepare_connection(&mut self) -> Result<()> {
        let durable=state(&self.conn)?;
        let known=self.session.or(self.requested);
        if durable!=known { return Err("capture state changed between connections".into()); }
        self.requested=durable;
        self.session=None;
        Ok(())
    }

    pub fn connected(&self) -> bool { self.session.is_some() }

    pub fn resume(&self) -> (Uuid,u64) {
        self.requested.map(|s|(s.epoch,s.after as u64)).unwrap_or((Uuid::nil(),0))
    }

    pub fn consume(&mut self, line: &[u8]) -> Result<()> {
        if line.is_empty() || line.len()>MAX_FRAME || line.contains(&b'\n') {
            return Err("invalid capture frame length".into());
        }
        if self.session.is_none() {
            let welcome:Welcome=serde_json::from_slice(line)?;
            if welcome.kind!="replay_hello" || welcome.protocol!=1 { return Err("invalid replay welcome".into()); }
            let next=Cursor{epoch:epoch(&welcome.incarnation)?,after:number(&welcome.after)?};
            let prior=self.requested;
            let accepted=prior.filter(|s|s.epoch==next.epoch).map(|s|s.after).unwrap_or(0);
            if next.after!=accepted { return Err("unexpected replay resume cursor".into()); }
            let tx=self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if state(&tx)?!=prior { return Err("capture state changed before welcome".into()); }
            if prior.map(|s|s.epoch)!=Some(next.epoch) {
                // An old incarnation must not silently become current again.
                // Preserve archived rows; use a new capture DB for intentional restore.
                tx.execute("INSERT INTO capture_epochs(incarnation) VALUES(?1)",[next.epoch.simple().to_string()])?;
                tx.execute("INSERT INTO capture_state VALUES(1,?1,0)
                    ON CONFLICT(singleton) DO UPDATE SET incarnation=excluded.incarnation,after_id=0",
                    [next.epoch.simple().to_string()])?;
            }
            tx.commit()?;
            self.session=Some(next);
            return Ok(());
        }
        let prior=self.session.ok_or("missing welcome")?;
        let value:Value=serde_json::from_slice(line)?;
        if value.get("type").is_some() {
            let frame:Control=serde_json::from_slice(line)?;
            let id=match frame {
                Control::Heartbeat{incarnation}=>incarnation,
                Control::ProcessSnapshot{incarnation,rows,truncated}=>{
                    let _=truncated;
                    if rows.len()>48 || rows.iter().any(|r|!r.is_object()) { return Err("invalid process snapshot".into()); }
                    incarnation
                }
            };
            if epoch(&id)?!=prior.epoch { return Err("foreign replay control".into()); }
            return Ok(());
        }
        let event:Event=serde_json::from_slice(line)?;
        let id=number(&event.id)?;
        if epoch(&event.incarnation)?!=prior.epoch || prior.after.checked_add(1)!=Some(id) {
            return Err("foreign, duplicate or noncontiguous replay event".into());
        }
        if !event.record.is_object() || !matches!(event.record.get("type").and_then(Value::as_str),Some("event"|"rejected")) {
            return Err("invalid replay record".into());
        }
        let key=prior.epoch.simple().to_string();
        let tx=self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if state(&tx)?!=Some(prior) { return Err("capture state changed before event".into()); }
        tx.execute("INSERT INTO capture_events VALUES(?1,?2,?3)",params![key,id,event.record.to_string()])?;
        if tx.execute("UPDATE capture_state SET after_id=?1 WHERE singleton=1 AND incarnation=?2 AND after_id=?3",
            params![id,key,prior.after])?!=1 { return Err("capture cursor compare-and-set failed".into()); }
        tx.commit()?;
        self.session=Some(Cursor{epoch:prior.epoch,after:id});
        Ok(())
    }

    pub fn finish(&self) -> Result<()> {
        if self.session.is_none() { return Err("disconnected before replay welcome".into()); }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::os::unix::fs::PermissionsExt;
    fn frame(value:Value)->Vec<u8>{value.to_string().into_bytes()}
    fn welcome(id:Uuid,after:i64)->Vec<u8>{
        frame(json!({"type":"replay_hello","protocol":1,"incarnation":id.simple().to_string(),"after":after.to_string()}))
    }
    fn event(id:Uuid,seq:i64)->Vec<u8>{
        frame(json!({"incarnation":id.simple().to_string(),"id":seq.to_string(),"record":{"type":"rejected","reason":"fixture"}}))
    }
    #[test]
    fn atomic_resume_epoch_reset_and_archived_rows() {
        let dir=tempfile::tempdir().unwrap();
        fs::set_permissions(dir.path(),fs::Permissions::from_mode(0o700)).unwrap();
        let path=dir.path().join("capture.sqlite");
        let a=Uuid::new_v4(); let b=Uuid::new_v4();
        {
            let mut c=Capture::open(&path).unwrap();
            assert_eq!(c.resume(),(Uuid::nil(),0));
            assert!(Capture::open(&path).is_err());
            assert!(c.consume(&event(a,1)).is_err());
            assert!(c.consume(&welcome(a,1)).is_err());
            c.consume(&welcome(a,0)).unwrap();
            c.consume(&event(a,1)).unwrap();
            assert!(c.consume(&event(a,1)).is_err());
            assert!(c.consume(&event(a,3)).is_err());
            assert!(c.consume(&event(b,2)).is_err());
            // Deliberately abort the cursor update after the event insert.
            c.conn.execute_batch("CREATE TRIGGER fail_update BEFORE UPDATE ON capture_state BEGIN SELECT RAISE(ABORT,'fixture'); END;").unwrap();
            assert!(c.consume(&event(a,2)).is_err());
            let count:i64=c.conn.query_row("SELECT count(*) FROM capture_events",[],|r|r.get(0)).unwrap();
            assert_eq!(count,1);
            c.conn.execute_batch("DROP TRIGGER fail_update;").unwrap();
        }
        {
            let mut c=Capture::open(&path).unwrap();
            assert_eq!(c.resume(),(a,1));
            assert!(c.consume(&welcome(a,0)).is_err());
            c.consume(&welcome(a,1)).unwrap();
            c.consume(&event(a,2)).unwrap();
            assert!(c.consume(&welcome(b,0)).is_err());
        }
        {
            let mut c=Capture::open(&path).unwrap();
            c.consume(&welcome(b,0)).unwrap();
            c.consume(&event(b,1)).unwrap();
            let count:i64=c.conn.query_row("SELECT count(*) FROM capture_events",[],|r|r.get(0)).unwrap();
            assert_eq!(count,3);
        }
        let mut c=Capture::open(&path).unwrap();
        assert_eq!(c.resume(),(b,1));
        assert!(c.consume(&welcome(a,0)).is_err());
    }
    #[test]
    fn foreign_database_and_bad_frames_are_refused() {
        let dir=tempfile::tempdir().unwrap();
        fs::set_permissions(dir.path(),fs::Permissions::from_mode(0o700)).unwrap();
        let foreign=dir.path().join("foreign.sqlite");
        let conn=Connection::open(&foreign).unwrap();
        conn.execute_batch("CREATE TABLE foreign_data(x);").unwrap();
        drop(conn);
        fs::set_permissions(&foreign,fs::Permissions::from_mode(0o600)).unwrap();
        assert!(Capture::open(&foreign).is_err());
        let mut c=Capture::open(&dir.path().join("capture.sqlite")).unwrap();
        assert!(c.finish().is_err());
        assert!(c.consume(&vec![b'x';MAX_FRAME+1]).is_err());
        assert!(c.consume(b"{}\n").is_err());
        let id=Uuid::new_v4();
        c.consume(&welcome(id,0)).unwrap();
        assert!(c.consume(&frame(json!({"type":"heartbeat","incarnation":Uuid::new_v4().simple().to_string()}))).is_err());
        c.consume(&frame(json!({"type":"heartbeat","incarnation":id.simple().to_string()}))).unwrap();
        c.finish().unwrap();
    }
}
