//! Read-only retirement preflight. A successful check is NOT permission to move
//! or delete a segment. The future coordinator must hold the writer lease and
//! establish a cooperative producer seal before performing any archival action.
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use sha2::{Digest, Sha256};
use std::{fs::{self, OpenOptions}, io::Read, os::unix::fs::{MetadataExt, OpenOptionsExt}, path::Path, time::Duration};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
const MAX_BYTES: u64 = 64 * 1024 * 1024;
const ANCHOR: usize = 128;

/// Caller-supplied immutable segment evidence. No producer authentication is
/// implied; this verifies bytes against the receipt and a committed cursor.
pub fn verify_sealed_segment(db: &Path, log: &Path, expected: uuid::Uuid,
    sealed_bytes: u64, sealed_sha256: &[u8;32]) -> Result<()> {
    if !log.is_absolute() || expected.is_nil() || sealed_bytes > MAX_BYTES {
        return Err("invalid retirement preflight scope".into());
    }
    let mut conn = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    conn.busy_timeout(Duration::from_millis(250))?;
    conn.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF;")?;
    let tx = conn.transaction()?;
    let app: i64 = tx.query_row("PRAGMA application_id", [], |r| r.get(0))?;
    if app != 1096045644 { return Err("foreign database".into()); }
    let epoch: String = tx.query_row("SELECT incarnation FROM replay_identity WHERE singleton=1", [], |r| r.get(0))?;
    if epoch != expected.simple().to_string() { return Err("wrong database incarnation".into()); }
    let name = log.to_str().ok_or("log path must be UTF-8")?;
    let row: Option<(i64,String,Vec<u8>)> = tx.query_row(
        "SELECT c.offset,i.file_key,i.anchor_digest FROM spool_cursor c
        JOIN spool_identity i ON c.path=i.path WHERE c.path=?1", [name],
        |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?;
    let (offset,key,digest) = row.ok_or("no bound committed cursor")?;
    if u64::try_from(offset).ok() != Some(sealed_bytes) || digest.len() != 32 {
        return Err("segment not fully committed".into());
    }
    let mut file = OpenOptions::new().read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC).open(log)?;
    let before = file.metadata()?;
    // SAFETY: geteuid reads process identity.
    if !before.is_file() || before.nlink()!=1 || before.uid()!=unsafe{libc::geteuid()}
        || before.mode() & 0o077 != 0 || before.len()!=sealed_bytes
        || key!=format!("{}:{}",before.dev(),before.ino()) {
        return Err("unsafe or replaced segment".into());
    }
    let mut hash=Sha256::new();
    let mut anchor=Vec::new();
    let mut total=0u64;
    let mut buf=[0u8;8192];
    let mut bounded=(&mut file).take(sealed_bytes+1);
    loop {
        let n=bounded.read(&mut buf)?;
        if n==0 { break; }
        total+=n as u64;
        if total>sealed_bytes { return Err("segment grew".into()); }
        hash.update(&buf[..n]);
        if n>=ANCHOR {
            anchor.clear();
            anchor.extend_from_slice(&buf[n-ANCHOR..n]);
        } else {
            let excess=(anchor.len()+n).saturating_sub(ANCHOR);
            anchor.drain(..excess);
            anchor.extend_from_slice(&buf[..n]);
        }
    }
    let after=file.metadata()?;
    let path_meta=fs::symlink_metadata(log)?;
    if !path_meta.is_file() || path_meta.dev()!=before.dev() || path_meta.ino()!=before.ino()
        || after.nlink()!=1 || after.len()!=before.len()
        || after.mtime()!=before.mtime() || after.mtime_nsec()!=before.mtime_nsec()
        || after.ctime()!=before.ctime() || after.ctime_nsec()!=before.ctime_nsec() {
        return Err("segment changed during preflight".into());
    }
    if total!=sealed_bytes || (total>0 && anchor.last()!=Some(&b'\n'))
        || Sha256::digest(&anchor).as_slice()!=digest.as_slice()
        || hash.finalize().as_slice()!=sealed_sha256.as_slice() {
        return Err("sealed bytes disagree with committed boundary or receipt".into());
    }
    tx.commit()?;
    Ok(())
}
