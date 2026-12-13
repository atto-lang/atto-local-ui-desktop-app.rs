//! Read-only OS reconciliation of explicitly reported process identities.
//! No signal, attach, shell execution, or arbitrary process discovery.
use rusqlite::{params, Connection, Transaction};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Identity {
    boot_id: String,
    pid_namespace: String,
    start_ticks: u64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Lifecycle {
    phase: Phase,
    identity: Identity,
    app: String,
    backend: String,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Phase { Start, Heartbeat, Exit }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Observation { Alive, Zombie, Missing, Reused, Unknown }

fn status(reported_exit: bool, observation: Observation) -> &'static str {
    match (reported_exit, observation) {
        (true, Observation::Missing | Observation::Reused) => "reported_exit_confirmed",
        (true, Observation::Alive | Observation::Zombie) => "exit_reported_still_present",
        (true, Observation::Unknown) => "exit_reported_unverified",
        (false, Observation::Alive) => "running_observed",
        (false, Observation::Zombie) => "zombie_observed",
        (false, Observation::Missing | Observation::Reused) => "disappeared_without_exit",
        (false, Observation::Unknown) => "unknown",
    }
}

pub fn init(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS process_registry(
        instance TEXT PRIMARY KEY, pid INTEGER NOT NULL, identity TEXT NOT NULL,
        app TEXT NOT NULL, backend TEXT NOT NULL, last_seq TEXT NOT NULL,
        reported_exit INTEGER NOT NULL, observed TEXT NOT NULL);
        CREATE INDEX IF NOT EXISTS ix_process_registry_app ON process_registry(app);
        CREATE TABLE IF NOT EXISTS process_observed_at(instance TEXT PRIMARY KEY, observed_ms INTEGER NOT NULL);")
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .ok().and_then(|d| i64::try_from(d.as_millis()).ok()).unwrap_or(0)
}

/// Clear freshness on daemon restart. Historical observations remain in telemetry.
pub fn invalidate_observations(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM process_observed_at", [])?;
    Ok(())
}

/// Read a bounded, coherent current projection, independent of old event replay.
pub fn snapshot(conn: &Connection) -> rusqlite::Result<Value> {
    snapshot_at(conn, now_ms())
}

fn snapshot_at(conn: &Connection, now: i64) -> rusqlite::Result<Value> {
    let mut stmt = conn.prepare("SELECT p.instance,p.pid,p.app,p.backend,p.reported_exit,p.observed,
        coalesce(t.observed_ms,0) FROM process_registry p
        LEFT JOIN process_observed_at t ON t.instance=p.instance
        ORDER BY p.reported_exit,p.app,p.instance LIMIT 49")?;
    let mut rows = stmt.query([])?;
    let mut result = Vec::new();
    let mut truncated = false;
    while let Some(r) = rows.next()? {
        if result.len() == 48 { truncated = true; break; }
        let observed: String = r.get(5)?;
        let at: i64 = r.get(6)?;
        let fresh = at > 0 && now >= at && now-at <= 10_000;
        result.push(json!({"instance":r.get::<_,String>(0)?,"pid":r.get::<_,u32>(1)?,
            "app":r.get::<_,String>(2)?,"backend":r.get::<_,String>(3)?,
            "reported_exit":r.get::<_,bool>(4)?,
            "status":if fresh { observed.as_str() } else {"unknown"},
            "observation_fresh":fresh,"observed_ms":at.to_string()}));
    }
    loop {
        let value = json!({"type":"process_snapshot","rows":result,"truncated":truncated});
        if value.to_string().len() <= 60_000 { return Ok(value); }
        result.pop();
        truncated = true;
    }
}

fn valid_label(s: &str, max: usize) -> bool {
    !s.is_empty() && s.len() <= max && !s.chars().any(char::is_control)
}

fn seq_key(seq: u64) -> String { format!("{seq:020}") }

/// Apply inside the same transaction as the durable telemetry row and log cursor.
/// Returns false for invalid, conflicting or stale records; raw evidence is retained.
pub fn apply(tx: &Transaction<'_>, instance: &str, pid: u32, seq: u64, data: &Value) -> rusqlite::Result<bool> {
    let Ok(v) = serde_json::from_value::<Lifecycle>(data.clone()) else { return Ok(false); };
    if !valid_label(instance,128) || pid == 0 ||
        !valid_label(&v.app,256) || !valid_label(&v.backend,64) ||
        !valid_label(&v.identity.boot_id,128) || !valid_label(&v.identity.pid_namespace,128) ||
        v.identity.start_ticks == 0 { return Ok(false); }
    let identity = serde_json::to_string(&v.identity).map_err(|_| rusqlite::Error::InvalidQuery)?;
    let seq = seq_key(seq);
    let existing = tx.query_row("SELECT pid,identity,app,backend,last_seq,reported_exit FROM process_registry WHERE instance=?1",
        [instance], |r| Ok((r.get::<_,u32>(0)?, r.get::<_,String>(1)?, r.get::<_,String>(2)?,r.get::<_,String>(3)?,r.get::<_,String>(4)?,r.get::<_,bool>(5)?)));
    match existing {
        Ok((old_pid, old_identity, old_app, old_backend, old_seq, exited)) => {
            if old_pid != pid || old_identity != identity || old_app != v.app || old_backend != v.backend ||
                seq <= old_seq || exited || v.phase == Phase::Start { return Ok(false); }
            tx.execute("UPDATE process_registry SET last_seq=?1,reported_exit=?2 WHERE instance=?3",
                params![seq, v.phase == Phase::Exit, instance])?;
            if v.phase == Phase::Exit { tx.execute("DELETE FROM process_observed_at WHERE instance=?1",[instance])?; }
        }
        Err(rusqlite::Error::QueryReturnedNoRows) if v.phase == Phase::Start => {
            tx.execute("INSERT INTO process_registry VALUES(?1,?2,?3,?4,?5,?6,0,'unknown')",
                params![instance,pid,identity,v.app,v.backend,seq])?;
        }
        Err(rusqlite::Error::QueryReturnedNoRows) => return Ok(false),
        Err(e) => return Err(e),
    }
    Ok(true)
}

#[cfg(target_os = "linux")]
fn parse_stat(raw: &str, pid: u32) -> Option<(char,u64)> {
    let (prefix, tail) = raw.rsplit_once(") ")?;
    if prefix.split_once(" (")?.0.parse::<u32>().ok()? != pid { return None; }
    let fields: Vec<_> = tail.split_ascii_whitespace().collect();
    let state = fields.first()?.chars().next()?;
    let ticks = fields.get(19)?.parse::<u64>().ok()?;
    Some((state,ticks))
}

#[cfg(target_os = "linux")]
fn observe(pid: u32, expected: &Identity) -> Observation {
    use std::{fs, io::ErrorKind};
    let Ok(boot) = fs::read_to_string("/proc/sys/kernel/random/boot_id") else { return Observation::Unknown; };
    let Ok(namespace) = fs::read_link("/proc/self/ns/pid") else { return Observation::Unknown; };
    if boot.trim() != expected.boot_id || namespace.to_str() != Some(expected.pid_namespace.as_str()) { return Observation::Unknown; }
    let raw = match fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(raw) => raw,
        // A hidden procfs entry is indistinguishable from an absent process.
        Err(e) if e.kind() == ErrorKind::NotFound => {
            // ESRCH is an observation only; signal 0 does not deliver a signal.
            // SAFETY: positive PID checked; zero signal is an existence check.
            let Ok(p) = i32::try_from(pid) else { return Observation::Unknown; };
            if p <= 0 { return Observation::Unknown; }
            if unsafe { libc::kill(p,0) } != 0 &&
                std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
                return Observation::Missing;
            }
            return Observation::Unknown;
        }
        Err(_) => return Observation::Unknown,
    };
    let Ok(target_ns) = fs::read_link(format!("/proc/{pid}/ns/pid")) else { return Observation::Unknown; };
    if target_ns != namespace { return Observation::Unknown; }
    let Some((state,ticks)) = parse_stat(&raw,pid) else { return Observation::Unknown; };
    if ticks != expected.start_ticks { return Observation::Reused; }
    match state {
        'Z' => Observation::Zombie,
        'X' | 'x' => Observation::Unknown,
        'R' | 'S' | 'D' | 'T' | 't' | 'I' | 'P' | 'W' => Observation::Alive,
        _ => Observation::Unknown,
    }
}

#[cfg(not(target_os = "linux"))]
fn observe(_pid: u32, _expected: &Identity) -> Observation { Observation::Unknown }

/// Bounded batches with a rotating cursor. No automatic termination.
pub fn reconcile(conn: &mut Connection, after: &mut String) -> rusqlite::Result<()> {
    let rows = {
        let mut stmt = conn.prepare("SELECT instance,pid,identity,reported_exit,observed,last_seq FROM process_registry WHERE instance>?1 ORDER BY instance LIMIT 64")?;
        let rows = stmt.query_map([after.as_str()], |r| Ok((r.get::<_,String>(0)?,r.get::<_,u32>(1)?,r.get::<_,String>(2)?,r.get::<_,bool>(3)?,r.get::<_,String>(4)?,r.get::<_,String>(5)?)))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    if rows.is_empty() { after.clear(); return Ok(()); }
    let next = rows.last().unwrap().0.clone();
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    for (instance,pid,identity,exited,previous,seq) in rows {
        let obs = serde_json::from_str::<Identity>(&identity).map(|v| observe(pid,&v)).unwrap_or(Observation::Unknown);
        let current = status(exited,obs);
        if tx.execute("UPDATE process_registry SET observed=?1 WHERE instance=?2 AND last_seq=?3 AND observed=?4",
            params![current,instance,seq,previous])? != 1 { continue; }
        tx.execute("INSERT INTO process_observed_at(instance,observed_ms) VALUES(?1,?2)
            ON CONFLICT(instance) DO UPDATE SET observed_ms=excluded.observed_ms",params![instance,now_ms()])?;
        if previous != current {
            let body = json!({"type":"process_observation","instance":instance,"pid":pid,"status":current,"reported_exit":exited,"source":"host_os_observation"});
            tx.execute("INSERT INTO telemetry(body) VALUES(?1)",[body.to_string()])?;
        }
    }
    tx.commit()?;
    *after = next;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unknown_is_not_death_and_pid_reuse_is_not_liveness() {
        assert_eq!(status(false,Observation::Unknown),"unknown");
        assert_eq!(status(false,Observation::Reused),"disappeared_without_exit");
        assert_eq!(status(false,Observation::Zombie),"zombie_observed");
        assert_eq!(status(true,Observation::Alive),"exit_reported_still_present");
        assert_eq!(status(true,Observation::Missing),"reported_exit_confirmed");
    }
    #[test]
    fn registry_identity_and_terminal_sequence() {
        let mut conn=Connection::open_in_memory().unwrap();
        init(&conn).unwrap();
        let tx=conn.transaction().unwrap();
        let mut d=json!({"phase":"start","identity":{"boot_id":"boot","pid_namespace":"pid:[1]","start_ticks":5},"app":"billing","backend":"java"});
        assert!(apply(&tx,"i",10,1,&d).unwrap());
        assert!(!apply(&tx,"i",11,2,&d).unwrap());
        d["phase"]=json!("heartbeat");
        assert!(!apply(&tx,"i",10,1,&d).unwrap());
        assert!(apply(&tx,"i",10,2,&d).unwrap());
        d["phase"]=json!("exit");
        assert!(apply(&tx,"i",10,3,&d).unwrap());
        d["phase"]=json!("heartbeat");
        assert!(!apply(&tx,"i",10,4,&d).unwrap());
        assert!(apply(&tx,"other",10,4,&d).unwrap()==false);
        tx.commit().unwrap();
    }
    #[test]
    fn snapshot_expiry_and_bound() {
        let mut conn=Connection::open_in_memory().unwrap();
        init(&conn).unwrap();
        let tx=conn.transaction().unwrap();
        let d=json!({"phase":"start","identity":{"boot_id":"boot","pid_namespace":"pid:[1]","start_ticks":5},"app":"billing","backend":"java"});
        for i in 0..50 { assert!(apply(&tx,&format!("i{i:02}"),10,1,&d).unwrap()); }
        tx.commit().unwrap();
        conn.execute("UPDATE process_registry SET observed='running_observed'",[]).unwrap();
        conn.execute("INSERT INTO process_observed_at SELECT instance,1000 FROM process_registry",[]).unwrap();
        let fresh=snapshot_at(&conn,1001).unwrap();
        assert_eq!(fresh["rows"].as_array().unwrap().len(),48);
        assert_eq!(fresh["truncated"],true);
        assert_eq!(fresh["rows"][0]["status"],"running_observed");
        for now in [999,11001] { assert_eq!(snapshot_at(&conn,now).unwrap()["rows"][0]["status"],"unknown"); }
        invalidate_observations(&conn).unwrap();
        assert_eq!(snapshot_at(&conn,1001).unwrap()["rows"][0]["status"],"unknown");
    }

    #[cfg(target_os="linux")]
    #[test]
    fn proc_stat_handles_spaces_and_parentheses() {
        let raw=format!("42 (name ) with spaces) Z {} 123 0",vec!["0";18].join(" "));
        assert_eq!(parse_stat(&raw,42),Some(('Z',123)));
        assert_eq!(parse_stat(&raw,41),None);
        let pid=std::process::id();
        let raw=std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
        let (_,ticks)=parse_stat(&raw,pid).unwrap();
        let id=Identity{boot_id:std::fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap().trim().into(),
            pid_namespace:std::fs::read_link("/proc/self/ns/pid").unwrap().to_str().unwrap().into(),start_ticks:ticks};
        assert_eq!(observe(pid,&id),Observation::Alive);
    }
}
