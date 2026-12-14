//! Host-only append-only telemetry spool. No guest runtime linkage.
use rusqlite::{params, Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{fs::File, io::{BufRead, BufReader, Read, Seek, SeekFrom}, path::{Path, PathBuf}, time::Duration};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
const MAX_LINE: u64 = 16 * 1024;
const BATCH: usize = 64;
#[cfg(unix)]
const ANCHOR: usize = 128;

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

fn initialize(db: &Path) -> Result<Connection> {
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
        #[cfg(unix)]
        tx.execute_batch("CREATE TABLE IF NOT EXISTS spool_identity(
            path TEXT PRIMARY KEY, file_key TEXT NOT NULL, anchor_digest BLOB NOT NULL);
            CREATE UNIQUE INDEX IF NOT EXISTS spool_identity_unique_file ON spool_identity(file_key);")?;
        tx.commit()?;
    }
    conn.execute_batch("PRAGMA journal_mode=WAL;")?;
    atto_local_ui::process_registry::init(&conn)?;
    Ok(conn)
}

/// Runtime operations never create a replacement database or migrate its schema.
fn open_bound_writer(db: &Path) -> Result<Connection> {
    let conn = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    conn.busy_timeout(Duration::from_millis(250))?;
    conn.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA synchronous=FULL;")?;
    Ok(conn)
}

fn require_incarnation(conn: &Connection, expected: uuid::Uuid) -> Result<()> {
    let app: i64 = conn.query_row("PRAGMA application_id", [], |r| r.get(0))?;
    if app != 1096045644 || read_incarnation(conn)? != expected {
        return Err("database incarnation changed; restart daemon".into());
    }
    Ok(())
}

#[cfg(test)]
pub fn ingest(db: &Path, log: &Path) -> Result<()> {
    let mut conn = initialize(db)?;
    let expected = read_incarnation(&conn)?;
    ingest_on_connection(&mut conn, log, expected)
}

#[cfg(unix)]
fn open_spool(log: &Path) -> Result<File> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let file = std::fs::OpenOptions::new().read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(log)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.nlink() != 1 {
        return Err("spool must be a single-link regular file".into());
    }
    Ok(file)
}

#[cfg(not(unix))]
fn open_spool(log: &Path) -> Result<File> {
    if !std::fs::symlink_metadata(log)?.file_type().is_file() {
        return Err("spool must be a regular file, not a symlink".into());
    }
    Ok(File::open(log)?)
}

/// Pin the opened file and verify a bounded digest of the committed boundary.
/// Does not authenticate producers or detect changes outside the anchor window.
#[cfg(unix)]
fn check_boundary(tx: &rusqlite::Transaction<'_>, path: &str, file: &mut File, offset: i64)
    -> Result<(String, Vec<u8>)> {
    use rusqlite::OptionalExtension;
    use sha2::{Digest, Sha256};
    use std::os::unix::fs::MetadataExt;
    let meta = file.metadata()?;
    let key = format!("{}:{}", meta.dev(), meta.ino());
    let owner: Option<String> = tx.query_row("SELECT path FROM spool_identity WHERE file_key=?1",
        [&key], |r| r.get(0)).optional()?;
    if owner.as_deref().is_some_and(|p| p != path) {
        return Err("spool file renamed or inode reused; refuse replay under another path".into());
    }
    let saved: Option<(String, Vec<u8>)> = tx.query_row(
        "SELECT file_key, anchor_digest FROM spool_identity WHERE path=?1", [path],
        |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    let length = (offset as u64).min(ANCHOR as u64) as usize;
    let mut anchor = vec![0; length];
    match saved {
        Some((old_key, digest)) => {
            if old_key != key || digest.len() != 32 {
                return Err("spool file identity changed; use a new segment name".into());
            }
            file.seek(SeekFrom::Start(offset as u64 - length as u64))?;
            file.read_exact(&mut anchor)?;
            if Sha256::digest(&anchor).as_slice() != digest.as_slice() {
                return Err("committed spool boundary changed; preserve evidence and stop".into());
            }
        }
        None if offset == 0 => {}
        None => return Err("legacy nonzero spool cursor has no file identity; explicit rebuild required".into()),
    }
    Ok((key, anchor))
}

#[cfg(unix)]
fn append_anchor(anchor: &mut Vec<u8>, bytes: &[u8]) {
    if bytes.len() >= ANCHOR {
        anchor.clear();
        anchor.extend_from_slice(&bytes[bytes.len()-ANCHOR..]);
    } else {
        let excess = (anchor.len() + bytes.len()).saturating_sub(ANCHOR);
        anchor.drain(..excess);
        anchor.extend_from_slice(bytes);
    }
}

fn ingest_on_connection(conn: &mut Connection, log: &Path, expected: uuid::Uuid) -> Result<()> {
    let path = log.to_str().ok_or("log path must be UTF-8")?;
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    require_incarnation(&tx, expected)?;
    tx.execute("INSERT OR IGNORE INTO spool_cursor VALUES(?1, 0)", [path])?;
    let mut offset: i64 = tx.query_row("SELECT offset FROM spool_cursor WHERE path=?1", [path], |r| r.get(0))?;
    if offset < 0 { return Err("spool identity mismatch".into()); }
    let mut file = open_spool(log)?;
    if !file.metadata()?.is_file() || file.metadata()?.len() < offset as u64 {
        return Err("spool truncated or not a regular file; rotation is unsupported in v0".into());
    }
    #[cfg(unix)]
    let (file_key, mut anchor) = check_boundary(&tx, path, &mut file, offset)?;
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
        #[cfg(unix)]
        append_anchor(&mut anchor, &bytes);
    }
    tx.execute("UPDATE spool_cursor SET offset=?1 WHERE path=?2", params![offset,path])?;
    #[cfg(unix)]
    {
        use sha2::{Digest, Sha256};
        let digest = Sha256::digest(&anchor).to_vec();
        tx.execute("INSERT INTO spool_identity(path,file_key,anchor_digest) VALUES(?1,?2,?3)
            ON CONFLICT(path) DO UPDATE SET file_key=excluded.file_key, anchor_digest=excluded.anchor_digest",
            params![path,file_key,digest])?;
    }
    tx.commit()?;
    Ok(())
}

/// Each producer owns its own append-only file. Rotation uses a new, unique
/// filename; old segments must remain until a future explicit retention protocol.
fn spool_paths(root: &Path) -> Result<Vec<PathBuf>> {
    if root.is_file() { return Ok(vec![root.to_owned()]); }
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
    Ok(paths)
}

/// Startup may initialize an empty spool. No fake segment or event is necessary.
pub fn initialize_spool(db: &Path, root: &Path) -> Result<uuid::Uuid> {
    let paths = spool_paths(root)?;
    let mut conn = initialize(db)?;
    let expected = read_incarnation(&conn)?;
    for path in paths { ingest_on_connection(&mut conn, &path, expected)?; }
    Ok(expected)
}

/// The identity is checked on the same connection and within each ingest
/// transaction. A missing or foreign replacement must not acquire a schema.
pub fn ingest_spool_bound(db: &Path, root: &Path, expected: uuid::Uuid) -> Result<()> {
    let paths = spool_paths(root)?;
    let mut conn = open_bound_writer(db)?;
    require_incarnation(&conn, expected)?;
    for path in paths { ingest_on_connection(&mut conn, &path, expected)?; }
    Ok(())
}

pub fn reconcile_processes(db: &Path, after: &mut String, expected: uuid::Uuid) -> Result<()> {
    let mut conn = open_bound_writer(db)?;
    require_incarnation(&conn, expected)?;
    // Reconcile uses this same open connection (no second path lookup).
    atto_local_ui::process_registry::reconcile(&mut conn,after)?;
    Ok(())
}

pub fn reset_process_freshness(db: &Path, expected: uuid::Uuid) -> Result<()> {
    let conn = open_bound_writer(db)?;
    require_incarnation(&conn, expected)?;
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

#[cfg(test)]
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
        initialize_spool(&db, dir.path()).unwrap();
        assert_eq!(replay(&db, 0).unwrap().len(), 2);
        initialize_spool(&db, dir.path()).unwrap();
        assert_eq!(replay(&db, 0).unwrap().len(), 2);
        std::fs::OpenOptions::new().append(true).open(&a).unwrap().write_all(b"\n").unwrap();
        std::fs::write(dir.path().join("a-002.jsonl"), "invalid\n").unwrap();
        initialize_spool(&db, dir.path()).unwrap();
        assert_eq!(replay(&db, 0).unwrap().len(), 4);
    }

    #[test]
    fn empty_spool_and_replacement_writer_refusal() {
        let dir = tempfile::tempdir().unwrap();
        let spool = dir.path().join("spool");
        std::fs::create_dir(&spool).unwrap();
        let db = dir.path().join("events.sqlite");
        let other = dir.path().join("other.sqlite");
        let expected = initialize_spool(&db, &spool).unwrap();
        assert!(replay(&db, 0).unwrap().is_empty());
        assert_eq!(initialize_spool(&db, &spool).unwrap(), expected);
        ingest_spool_bound(&db, &spool, expected).unwrap();
        std::fs::write(spool.join("producer.jsonl"), "invalid\n").unwrap();
        ingest_spool_bound(&db, &spool, expected).unwrap();
        assert_eq!(replay(&db, 0).unwrap().len(), 1);
        let new = initialize_spool(&other, &spool).unwrap();
        assert_ne!(expected, new);
        let before = replay(&other, 0).unwrap();
        std::fs::write(spool.join("second.jsonl"), "invalid\n").unwrap();
        assert!(ingest_spool_bound(&other, &spool, expected).is_err());
        assert_eq!(replay(&other, 0).unwrap(), before);
        assert!(reconcile_processes(&other, &mut String::new(), expected).is_err());
        let missing = dir.path().join("missing.sqlite");
        assert!(ingest_spool_bound(&missing, &spool, expected).is_err());
        assert!(!missing.exists());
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

    #[cfg(unix)]
    #[test]
    fn spool_identity_refuses_replacement_and_rewrite() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("events.jsonl");
        let db = dir.path().join("events.sqlite");
        std::fs::write(&path, "first\n").unwrap();
        let id = initialize_spool(&db, &path).unwrap();
        let before = replay(&db, 0).unwrap();
        let old = dir.path().join("held-old");
        std::fs::rename(&path, &old).unwrap();
        assert!(ingest_spool_bound(&db, &old, id).is_err());
        assert_eq!(replay(&db, 0).unwrap(), before);
        std::fs::write(&path, "first\nsecond\n").unwrap();
        assert!(ingest_spool_bound(&db, &path, id).is_err());
        assert_eq!(replay(&db, 0).unwrap(), before);
        std::fs::remove_file(&path).unwrap();
        std::fs::rename(&old, &path).unwrap();
        std::fs::write(&path, "other\nsecond\n").unwrap();
        assert!(ingest_spool_bound(&db, &path, id).is_err());
        assert_eq!(replay(&db, 0).unwrap(), before);
        std::fs::write(&path, "first\nsecond\n").unwrap();
        ingest_spool_bound(&db, &path, id).unwrap();
        assert_eq!(replay(&db, 0).unwrap().len(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn legacy_nonzero_cursor_and_link_aliases_are_refused() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("events.jsonl");
        let db = dir.path().join("events.sqlite");
        std::fs::write(&path, "first\n").unwrap();
        let id = initialize_spool(&db, &path).unwrap();
        let before = replay(&db, 0).unwrap();
        let alias = dir.path().join("alias.jsonl");
        symlink(&path, &alias).unwrap();
        assert!(ingest_spool_bound(&db, &alias, id).is_err());
        std::fs::remove_file(&alias).unwrap();
        std::fs::hard_link(&path, &alias).unwrap();
        assert!(ingest_spool_bound(&db, &path, id).is_err());
        std::fs::remove_file(&alias).unwrap();
        let conn = Connection::open(&db).unwrap();
        conn.execute("DELETE FROM spool_identity", []).unwrap();
        drop(conn);
        assert!(ingest_spool_bound(&db, &path, id).is_err());
        assert_eq!(replay(&db, 0).unwrap(), before);
    }

    #[cfg(unix)]
    #[test]
    fn retirement_preflight_refuses_uncommitted_and_changed_bytes() {
        use sha2::{Digest,Sha256};
        use std::os::unix::fs::PermissionsExt;
        use atto_local_ui::retirement::verify_sealed_segment;
        let dir=tempfile::tempdir().unwrap();
        let path=dir.path().join("events.jsonl");
        let db=dir.path().join("events.sqlite");
        let raw=format!("{}\n","x".repeat(256)).into_bytes();
        std::fs::write(&path,&raw).unwrap();
        std::fs::set_permissions(&path,std::fs::Permissions::from_mode(0o600)).unwrap();
        let epoch=initialize_spool(&db,&path).unwrap();
        let digest:[u8;32]=Sha256::digest(&raw).into();
        let before=replay(&db,0).unwrap();
        verify_sealed_segment(&db,&path,epoch,raw.len() as u64,&digest).unwrap();
        assert!(verify_sealed_segment(&db,&path,uuid::Uuid::new_v4(),raw.len() as u64,&digest).is_err());
        assert!(verify_sealed_segment(&db,&path,epoch,raw.len() as u64,&[0;32]).is_err());
        let mut extra=raw.clone(); extra.extend_from_slice(b"partial");
        std::fs::write(&path,&extra).unwrap();
        assert!(verify_sealed_segment(&db,&path,epoch,raw.len() as u64,&digest).is_err());
        let mut changed=raw.clone(); changed[0]=b'y';
        std::fs::write(&path,&changed).unwrap();
        assert!(verify_sealed_segment(&db,&path,epoch,raw.len() as u64,&digest).is_err());
        assert_eq!(replay(&db,0).unwrap(),before);
        assert_eq!(std::fs::read(&path).unwrap(),changed);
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
