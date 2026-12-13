use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::{path::Path, process::Stdio, time::Duration};
use tokio::{io::AsyncReadExt, process::Command, time::timeout};

pub struct Units {
    pub generation: i64,
    pub rows: Vec<(String, String, String)>,
    pub truncated: bool,
}

pub fn units(db: &Path, search: &str) -> rusqlite::Result<Units> {
    let conn = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    conn.busy_timeout(Duration::from_millis(250))?;
    conn.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF;")?;
    let start = std::time::Instant::now();
    conn.progress_handler(1000, Some(move || start.elapsed() > Duration::from_secs(2)));
    let tx = conn.unchecked_transaction()?;
    let version: String = tx.query_row("SELECT value FROM meta WHERE key='schema_version'", [], |r| r.get(0))?;
    if version != "1" { return Err(rusqlite::Error::InvalidQuery); }
    let generation = tx.query_row("SELECT CAST(value AS INTEGER) FROM meta WHERE key='generation'", [], |r| r.get(0))?;
    let mut stmt = tx.prepare("SELECT substr(path,1,1024), substr(outcome,1,128), substr(compiler_version,1,256) FROM units WHERE instr(path, ?1) > 0 OR ?1 = '' ORDER BY path LIMIT 101")?;
    let mut rows = stmt.query_map([search], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let truncated = rows.len() > 100;
    rows.truncate(100);
    drop(stmt);
    tx.commit()?;
    Ok(Units { generation, rows, truncated })
}

pub fn aql(kind: &str, target: &str) -> Result<String, &'static str> {
    if target.len() > 512 || target.chars().any(char::is_control) { return Err("invalid target"); }
    if kind == "manifest" { return Ok("FROM index.manifest".into()); }
    let dataset = match kind {
        "symbol" => "index.symbol",
        "references" => "index.references",
        "callers" => "index.callers",
        "callees" => "index.callees",
        _ => return Err("unsupported query"),
    };
    if target.trim().is_empty() { return Err("target required"); }
    let encoded = serde_json::to_string(target).map_err(|_| "invalid target")?;
    let depth = if matches!(kind, "callers" | "callees") { " AND depth eq 3" } else { "" };
    Ok(format!("FROM {dataset} WHERE target eq {encoded}{depth} LIMIT 30"))
}

pub async fn semantic(binary: &Path, db: &Path, aql: &str) -> Result<Value, String> {
    const CAP: u64 = 1024 * 1024;
    let mut child = Command::new(binary)
        .arg("aql-preview").arg(aql).arg("--db").arg(db)
        .stdin(Stdio::null()).stderr(Stdio::null()).stdout(Stdio::piped())
        .kill_on_drop(true).spawn().map_err(|e| e.to_string())?;
    let stdout = child.stdout.take().ok_or("missing stdout")?;
    let work = async {
        let mut bytes = Vec::new();
        stdout.take(CAP + 1).read_to_end(&mut bytes).await.map_err(|e| e.to_string())?;
        if bytes.len() as u64 > CAP { return Err("response too large".into()); }
        if !child.wait().await.map_err(|e| e.to_string())?.success() { return Err("index query failed".into()); }
        serde_json::from_slice(&bytes).map_err(|e| e.to_string())
    };
    timeout(Duration::from_secs(5), work).await.map_err(|_| "index query timed out".to_owned())?
}

#[cfg(test)]
pub fn fixture(db: &Path) {
    let conn = Connection::open(db).unwrap();
    conn.execute_batch("CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
      INSERT INTO meta VALUES('schema_version','1'),('generation','7');
      CREATE TABLE units(path TEXT, outcome TEXT, compiler_version TEXT);
      INSERT INTO units VALUES('src/pay.atto','accepted','test'),('src/<unsafe>.atto','rejected','test');").unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn read_only_snapshot_and_literal_filter() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("index.sqlite");
        fixture(&db);
        let before = std::fs::read(&db).unwrap();
        assert_eq!(units(&db, "pay").unwrap().generation, 7);
        assert_eq!(units(&db, "pay").unwrap().rows.len(), 1);
        assert!(units(&db, "' OR 1=1 --").unwrap().rows.is_empty());
        assert_eq!(std::fs::read(&db).unwrap(), before);
        assert!(units(&dir.path().join("missing"), "").is_err());
        assert!(!dir.path().join("missing").exists());
    }
    #[test]
    fn typed_queries_only() {
        assert_eq!(aql("callers", "main").unwrap(), "FROM index.callers WHERE target eq \"main\" AND depth eq 3 LIMIT 30");
        assert_eq!(aql("symbol", "x\" LIMIT 100").unwrap(), "FROM index.symbol WHERE target eq \"x\\\" LIMIT 100\" LIMIT 30");
        assert!(aql("sql", "main").is_err());
        assert!(aql("symbol", "").is_err());
        assert!(aql("symbol", "x\n").is_err());
    }
}
