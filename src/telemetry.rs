//! Host-only append-only telemetry spool. No guest runtime linkage.
use rusqlite::{params, Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{fs::File, io::{BufRead, BufReader, Read, Seek, SeekFrom}, path::{Path, PathBuf}, time::Duration};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
const MAX_LINE: u64 = 16 * 1024;
const BATCH: usize = 64;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Event {
    v: u8,
    instance: String,
    pid: u32,
    seq: u64,
    timestamp_ms: u64,
    kind: Kind,
    data: Value,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind { ProcessStats, Log, Error, Lifecycle, Profiler, Debugger, Index, Coverage }

fn decode(line: &[u8]) -> Option<Event> {
    let event: Event = serde_json::from_slice(line).ok()?;
    if event.v != 1 || event.instance.is_empty() || event.instance.len() > 128 ||
        event.instance.chars().any(char::is_control) || event.pid == 0 ||
        !event.data.is_object() { return None; }
    Some(event)
}

pub fn ingest(db: &Path, log: &Path) -> Result<()> {
    let mut conn = Connection::open(db)?;
    conn.busy_timeout(Duration::from_millis(250))?;
    conn.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA synchronous=FULL;")?;
    // Never add telemetry tables to an existing index or arbitrary database.
    {
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let app: i64 = tx.query_row("PRAGMA application_id", [], |r| r.get(0))?;
        if app == 0 {
            let objects: i64 = tx.query_row("SELECT count(*) FROM sqlite_schema WHERE name NOT LIKE 'sqlite_%'", [], |r| r.get(0))?;
            if objects != 0 { return Err("not a dedicated telemetry database".into()); }
            tx.execute_batch("PRAGMA application_id=1096045644;
                CREATE TABLE spool_cursor(path TEXT PRIMARY KEY, offset INTEGER NOT NULL);
                CREATE TABLE telemetry(id INTEGER PRIMARY KEY AUTOINCREMENT, body TEXT NOT NULL);")?;
        } else if app != 1096045644 { return Err("not a dedicated telemetry database".into()); }
        // A legacy dedicated telemetry database acquires an identity exactly once.
        // The identity and its schema are committed atomically.
        tx.execute_batch("CREATE TABLE IF NOT EXISTS replay_identity(
            singleton INTEGER PRIMARY KEY CHECK(singleton=1), incarnation TEXT NOT NULL);")?;
        tx.execute("INSERT OR IGNORE INTO replay_identity VALUES(1,?1)",
            [uuid::Uuid::new_v4().simple().to_string()])?;
        read_incarnation(&tx)?;
        tx.commit()?;
    }
    conn.execute_batch("PRAGMA journal_mode=WAL;")?;
    atto_local_ui::process_registry::init(&conn)?;
    let path = log.to_str().ok_or("log path must be UTF-8")?;
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    tx.execute("INSERT OR IGNORE INTO spool_cursor VALUES(?1, 0)", [path])?;
    let mut offset: i64 = tx.query_row("SELECT offset FROM spool_cursor WHERE path=?1", [path], |r| r.get(0))?;
    if offset < 0 { return Err("spool identity mismatch".into()); }
    if !std::fs::symlink_metadata(log)?.file_type().is_file() { return Err("spool must be a regular file, not a symlink".into()); }
    let mut file = File::open(log)?;
    if !file.metadata()?.is_file() || file.metadata()?.len() < offset as u64 {
        return Err("spool truncated or not a regular file; rotation is unsupported in v0".into());
    }
    file.seek(SeekFrom::Start(offset as u64))?;
    let mut reader = BufReader::new(file);
    for _ in 0..BATCH {
        let mut bytes = Vec::new();
        let n = reader.by_ref().take(MAX_LINE + 1).read_until(b'\n', &mut bytes)?;
        if n == 0 { break; }
        if n as u64 > MAX_LINE { return Err("oversized spool line; ingestion halted".into()); }
        if bytes.last() != Some(&b'\n') { break; } // uncommitted tail; retry next poll
        let body = match decode(&bytes) {
            Some(event) => {
                let admitted = if matches!(&event.kind,Kind::Lifecycle) {
                    Some(atto_local_ui::process_registry::apply(&tx,&event.instance,event.pid,event.seq,&event.data)?)
                } else { None };
                json!({"type":"event","event":event,"lifecycle_admitted":admitted})
            },
            None => json!({"type":"rejected","offset":offset,"source":path,"reason":"invalid event schema"}),
        };
        tx.execute("INSERT INTO telemetry(body) VALUES(?1)", [body.to_string()])?;
        offset = offset.checked_add(n as i64).ok_or("offset overflow")?;
    }
    tx.execute("UPDATE spool_cursor SET offset=?1 WHERE path=?2", params![offset,path])?;
    tx.commit()?;
    Ok(())
}

/// Each producer owns its own append-only file. Rotation uses a new, unique
/// filename; old segments must remain until a future explicit retention protocol.
pub fn ingest_spool(db: &Path, root: &Path) -> Result<()> {
    if root.is_file() { return ingest(db, root); }
    let mut paths: Vec<PathBuf> = Vec::new();
    for entry in std::fs::read_dir(root)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("jsonl") { continue; }
        if !entry.file_type()?.is_file() { return Err("non-regular JSONL spool entry".into()); }
        paths.push(path);
        if paths.len() > 128 { return Err("spool segment limit exceeded".into()); }
    }
    paths.sort();
    // Initialize an empty directory without inventing a producer record.
    if paths.is_empty() { return Err("spool directory must contain at least one JSONL segment".into()); }
    for path in paths { ingest(db, &path)?; }
    Ok(())
}

pub fn reconcile_processes(db: &Path, after: &mut String) -> Result<()> {
    let mut conn = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    conn.busy_timeout(Duration::from_millis(250))?;
    conn.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA synchronous=FULL;")?;
    let app: i64 = conn.query_row("PRAGMA application_id", [], |r| r.get(0))?;
    if app != 1096045644 { return Err("not a dedicated telemetry database".into()); }
    atto_local_ui::process_registry::reconcile(&mut conn,after)?;
    Ok(())
}

pub fn reset_process_freshness(db: &Path) -> Result<()> {
    let conn = Connection::open_with_flags(db,OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let app:i64=conn.query_row("PRAGMA application_id",[],|r|r.get(0))?;
    if app != 1096045644 { return Err("not a dedicated telemetry database".into()); }
    atto_local_ui::process_registry::invalidate_observations(&conn)?;
    Ok(())
}

fn read_incarnation(conn: &Connection) -> Result<uuid::Uuid> {
    let id: String = conn.query_row("SELECT incarnation FROM replay_identity WHERE singleton=1", [], |r| r.get(0))?;
    let parsed = uuid::Uuid::parse_str(&id)?;
    if parsed.is_nil() || parsed.simple().to_string() != id {
        return Err("invalid replay incarnation".into());
    }
    Ok(parsed)
}

fn open_replay(db: &Path) -> Result<Connection> {
    let conn = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    conn.busy_timeout(Duration::from_millis(250))?;
    conn.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF;")?;
    let app: i64 = conn.query_row("PRAGMA application_id", [], |r| r.get(0))?;
    if app != 1096045644 { return Err("not a dedicated telemetry database".into()); }
    Ok(conn)
}

pub fn incarnation(db: &Path) -> Result<uuid::Uuid> {
    read_incarnation(&open_replay(db)?)
}

/// Resolve a requested cursor against the same read snapshot as the identity.
pub fn negotiate(db: &Path, running: uuid::Uuid, expected: uuid::Uuid, after: i64) -> Result<i64> {
    let mut conn = open_replay(db)?;
    let tx = conn.transaction()?;
    let actual = read_incarnation(&tx)?;
    if actual != running { return Err("database incarnation changed; restart daemon".into()); }
    if after < 0 || (expected.is_nil() && after != 0) { return Err("invalid resume cursor".into()); }
    let accepted = if expected == actual { after } else { 0 };
    let highest: i64 = tx.query_row("SELECT coalesce(max(id),0) FROM telemetry", [], |r| r.get(0))?;
    if accepted > highest { return Err("cursor beyond committed rows".into()); }
    tx.commit()?;
    Ok(accepted)
}

/// Identity, optional registry snapshot and event rows share one SQLite read transaction.
/// This avoids check-then-reopen races between identity verification and reading rows.
pub fn replay_bound(db: &Path, expected: uuid::Uuid, cursor: i64, snapshot: bool, v1: bool)
    -> Result<(Option<String>, Vec<(i64, String)>)> {
    let mut conn = open_replay(db)?;
    let tx = conn.transaction()?;
    if read_incarnation(&tx)? != expected { return Err("database incarnation changed; restart daemon".into()); }
    let epoch = expected.simple().to_string();
    let snapshot = if snapshot {
        let mut value = atto_local_ui::process_registry::snapshot(&tx)?;
        if v1 { value["incarnation"] = json!(epoch); }
        Some(value.to_string())
    } else { None };
    let mut result = Vec::new();
    {
        let mut stmt = tx.prepare("SELECT id, body FROM telemetry WHERE id > ?1 ORDER BY id LIMIT ?2")?;
        let rows = stmt.query_map(params![cursor, BATCH as i64], |r| Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?)))?;
        let mut next = cursor;
        for row in rows {
            let (id, body) = row?;
            if v1 && next.checked_add(1) != Some(id) { return Err("noncontiguous replay rows".into()); }
            let value: Value = serde_json::from_str(&body)?;
            let envelope = if v1 { json!({"incarnation":epoch,"id":id.to_string(),"record":value}) }
                else { json!({"id":id,"record":value}) };
            result.push((id, envelope.to_string()));
            next = id;
        }
    }
    tx.commit()?;
    Ok((snapshot, result))
}

#[allow(dead_code)]
pub fn process_snapshot(db: &Path) -> Result<String> {
    let conn=Connection::open_with_flags(db,OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    conn.busy_timeout(Duration::from_millis(250))?;
    conn.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF;")?;
    let app:i64=conn.query_row("PRAGMA application_id",[],|r|r.get(0))?;
    if app != 1096045644 { return Err("not a dedicated telemetry database".into()); }
    Ok(atto_local_ui::process_registry::snapshot(&conn)?.to_string())
}

#[cfg(test)]
pub fn replay(db: &Path, cursor: i64) -> Result<Vec<(i64, String)>> {
    let conn = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    conn.busy_timeout(Duration::from_millis(250))?;
    conn.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF;")?;
    let app: i64 = conn.query_row("PRAGMA application_id", [], |r| r.get(0))?;
    if app != 1096045644 { return Err("not a dedicated telemetry database".into()); }
    let mut stmt = conn.prepare("SELECT id, body FROM telemetry WHERE id > ?1 ORDER BY id LIMIT ?2")?;
    let rows = stmt.query_map(params![cursor, BATCH as i64], |r| Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?)))?;
    let mut result = Vec::new();
    for row in rows {
        let (id, body) = row?;
        let value: Value = serde_json::from_str(&body)?;
        result.push((id, json!({"id":id,"record":value}).to_string()));
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn complete_records_only_restart_replay_and_rejection() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("events.jsonl");
        let db = dir.path().join("events.sqlite");
        let mut file = File::create(&log).unwrap();
        let event = r#"{"v":1,"instance":"boot-a","pid":12,"seq":1,"timestamp_ms":100,"kind":"error","data":{"code":"E1"}}"#;
        write!(file, "{event}\ninvalid\n{event}").unwrap();
        file.flush().unwrap();
        ingest(&db, &log).unwrap();
        let first = replay(&db, 0).unwrap();
        assert_eq!(first.len(), 2);
        assert!(first[0].1.contains("E1"));
        assert!(first[1].1.contains("rejected"));
        ingest(&db, &log).unwrap();
        assert!(replay(&db, first[1].0).unwrap().is_empty());
        writeln!(file).unwrap();
        file.flush().unwrap();
        ingest(&db, &log).unwrap();
        assert_eq!(replay(&db, first[1].0).unwrap().len(), 1);
        assert_eq!(replay(&db, 0).unwrap().len(), 3);
        drop(file);
        File::create(&log).unwrap();
        assert!(ingest(&db, &log).is_err());
        assert_eq!(replay(&db, 0).unwrap().len(), 3);
    }

    #[test]
    fn independent_segment_cursors_and_rotation() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("events.sqlite");
        let a = dir.path().join("a-001.jsonl");
        let b = dir.path().join("b-001.jsonl");
        std::fs::write(&a, "invalid\npartial").unwrap();
        std::fs::write(&b, "invalid\n").unwrap();
        ingest_spool(&db, dir.path()).unwrap();
        assert_eq!(replay(&db, 0).unwrap().len(), 2);
        ingest_spool(&db, dir.path()).unwrap();
        assert_eq!(replay(&db, 0).unwrap().len(), 2);
        std::fs::OpenOptions::new().append(true).open(&a).unwrap().write_all(b"\n").unwrap();
        std::fs::write(dir.path().join("a-002.jsonl"), "invalid\n").unwrap();
        ingest_spool(&db, dir.path()).unwrap();
        assert_eq!(replay(&db, 0).unwrap().len(), 4);
    }

    #[test]
    fn persistent_incarnation_and_bound_replay() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("events.jsonl");
        let a = dir.path().join("a.sqlite");
        let b = dir.path().join("b.sqlite");
        std::fs::write(&log, "invalid\ninvalid\n").unwrap();
        ingest(&a, &log).unwrap();
        let old = incarnation(&a).unwrap();
        ingest(&a, &log).unwrap();
        assert_eq!(incarnation(&a).unwrap(), old);
        assert_eq!(negotiate(&a, old, old, 1).unwrap(), 1);
        assert!(negotiate(&a, old, old, 3).is_err());
        assert!(negotiate(&a, old, uuid::Uuid::nil(), 1).is_err());
        let (_, rows) = replay_bound(&a, old, 1, false, true).unwrap();
        let row: Value = serde_json::from_str(&rows[0].1).unwrap();
        assert_eq!(row["id"], "2");
        assert_eq!(row["incarnation"], old.simple().to_string());
        ingest(&b, &log).unwrap();
        let new = incarnation(&b).unwrap();
        assert_ne!(old, new);
        assert_eq!(negotiate(&b, new, old, 2).unwrap(), 0);
        assert!(negotiate(&b, old, old, 2).is_err());
        assert!(replay_bound(&b, old, 0, true, true).is_err());
    }

    #[test]
    fn refuses_foreign_database() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("static.sqlite");
        let log = dir.path().join("events.jsonl");
        std::fs::write(&log, "").unwrap();
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch("CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT);").unwrap();
        drop(conn);
        let before = std::fs::read(&db).unwrap();
        assert!(ingest(&db, &log).is_err());
        assert_eq!(std::fs::read(&db).unwrap(), before);
        assert!(replay(&db, 0).is_err());
    }

    #[test]
    fn oversized_record_rolls_back_batch() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("events.jsonl");
        let db = dir.path().join("events.sqlite");
        std::fs::write(&log, format!("invalid\n{}\n", "x".repeat(MAX_LINE as usize))).unwrap();
        assert!(ingest(&db, &log).is_err());
        assert!(replay(&db, 0).unwrap().is_empty());
    }
}
