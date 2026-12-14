#[path = "../telemetry.rs"]
mod telemetry;

use interprocess::local_socket::{
    tokio::{prelude::*, Stream},
    GenericFilePath, ListenerOptions, ToFsName,
};
use std::{io, path::PathBuf, sync::Arc, time::Duration};
use tokio::{io::{AsyncReadExt, AsyncWriteExt}, sync::{Notify, Semaphore}, time::{sleep, timeout}};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[tokio::main]
async fn main() -> Result<()> {
    let Some(config) = atto_local_ui::config::Config::load("atto-locald", include_str!("../../cli/locald.toml"), &["ATTO_LOCALD_LOG", "ATTO_LOCALD_DB", "ATTO_LOCALD_SOCKET", "ATTO_LOCALD_PRODUCER_SOCKET", "ATTO_LOCALD_RUNTIME_DIR"])? else { return Ok(()); };
    let log = PathBuf::from(config.required("ATTO_LOCALD_LOG")?).canonicalize()?;
    if !log.is_file() && !log.is_dir() { return Err("log must be an existing file or spool directory".into()); }
    let db = PathBuf::from(config.required("ATTO_LOCALD_DB")?);
    let runtime_dir = config.get("ATTO_LOCALD_RUNTIME_DIR");
    if runtime_dir.is_some() && (config.get("ATTO_LOCALD_SOCKET").is_some() || config.get("ATTO_LOCALD_PRODUCER_SOCKET").is_some()) {
        return Err("runtime-dir is exclusive with explicit subscriber/producer sockets".into());
    }
    #[cfg(not(unix))]
    if runtime_dir.is_some() { return Err("generation discovery is Unix only".into()); }
    #[cfg(unix)]
    let generation = runtime_dir.map(|p| atto_local_ui::discovery::Generation::acquire(&PathBuf::from(p))).transpose()?;
    #[cfg(unix)]
    let socket = match &generation { Some(g) => g.socket().to_owned(), None => config.required("ATTO_LOCALD_SOCKET")? };
    #[cfg(not(unix))]
    let socket = config.required("ATTO_LOCALD_SOCKET")?;
    atto_local_ui::endpoint::validate_parent(&socket)?;
    let token = std::env::var("ATTO_LOCALD_TOKEN")?;
    if token.len() != 32 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("ATTO_LOCALD_TOKEN must be 32 random hexadecimal characters".into());
    }
    #[cfg(unix)]
    let (db, lease) = atto_local_ui::endpoint::acquire_database_lease(&db)?;
    #[cfg(unix)]
    if let Some(g) = &generation { g.validate_storage(&db, &log)?; }
    #[cfg(unix)]
    let lease = Arc::new(lease);
    // The operator must provision a private user-owned directory/pipe ACL.
    // Never overwrite a socket owned by another running process.
    let options = ListenerOptions::new().name(socket.as_str().to_fs_name::<GenericFilePath>()?).try_overwrite(false);
    #[cfg(unix)]
    let options = if generation.is_some() { options.reclaim_name(false) } else { options };
    let listener = options.create_tokio()?;
    // Initialize before accepting any replay clients.
    let incarnation = telemetry::initialize_spool(&db, &log)?;
    telemetry::reset_process_freshness(&db, incarnation)?;
    #[cfg(unix)]
    if let Some(g) = &generation { g.publish()?; }
    let wake = Arc::new(Notify::new());
    let mut producer = start_producer(config.get("ATTO_LOCALD_PRODUCER_SOCKET"), &socket, &token, wake.clone())?;
    let token = Arc::new(token.into_bytes());
    let permits = Arc::new(Semaphore::new(8));
    let ingest_db = db.clone();
    let ingest_wake = wake.clone();
    #[cfg(unix)]
    let ingest_lease = lease.clone();
    let mut ingest = tokio::spawn(async move {
        let mut after = String::new();
        loop {
            let log = log.clone();
            let db = ingest_db.clone();
            #[cfg(unix)]
            let blocking_lease = ingest_lease.clone();
            after = tokio::task::spawn_blocking(move || {
                // Aborting the async task does not cancel a running blocking
                // write. Retain the lease until the blocking work exits.
                #[cfg(unix)]
                let _lease = blocking_lease;
                telemetry::ingest_spool_bound(&db,&log,incarnation)?;
                telemetry::reconcile_processes(&db,&mut after,incarnation)?;
                Ok::<_, Box<dyn std::error::Error + Send + Sync>>(after)
            }).await??;
            tokio::select! {
                _ = sleep(Duration::from_millis(250)) => {},
                _ = ingest_wake.notified() => {},
            }
            // Coalesce frequent notifications; do not permit a tight wake loop.
            sleep(Duration::from_millis(25)).await;
        }
        #[allow(unreachable_code)]
        Ok::<(), Box<dyn std::error::Error + Send + Sync>>(())
    });
    loop {
        tokio::select! {
            result = &mut ingest => { result??; return Err("ingestion stopped".into()); }
            result = &mut producer => { result??; return Err("producer listener stopped".into()); }
            signal = tokio::signal::ctrl_c() => { signal?; ingest.abort(); producer.abort(); return Ok(()); }
            connection = listener.accept() => {
                let stream = connection?;
                if let Ok(permit) = permits.clone().try_acquire_owned() {
                    let db = db.clone();
                    let token = token.clone();
                    tokio::spawn(async move {
                        let _permit = permit;
                        let _ = subscribe(stream, db, token, incarnation).await;
                    });
                }
            }
        }
    }
}

async fn subscribe(mut stream: Stream, db: PathBuf, token: Arc<Vec<u8>>, incarnation: uuid::Uuid) -> Result<()> {
    #[cfg(unix)]
    atto_local_ui::endpoint::require_same_user(&stream)?;
    // Protocol v0: 32 token bytes + unsigned big-endian 64-bit last-seen ID.
    let mut hello = [0u8; 40];
    timeout(Duration::from_secs(3), stream.read_exact(&mut hello)).await??;
    let diff = hello[..32].iter().zip(token.iter()).fold(0u8, |a, (l, r)| a | (*l ^ *r));
    if diff != 0 { return Err(io::Error::new(io::ErrorKind::PermissionDenied, "invalid session").into()); }
    let raw = u64::from_be_bytes(hello[32..].try_into()?);
    // Reserved impossible v0 cursor: opt in to version 1 without guessing protocol.
    let v1 = raw == u64::MAX;
    let mut cursor = if v1 {
        let mut resume = [0u8; 24];
        timeout(Duration::from_secs(3), stream.read_exact(&mut resume)).await??;
        let expected = uuid::Uuid::from_bytes(resume[..16].try_into()?);
        let after = i64::try_from(u64::from_be_bytes(resume[16..].try_into()?))?;
        let path = db.clone();
        let accepted = tokio::task::spawn_blocking(move || telemetry::negotiate(&path, incarnation, expected, after)).await??;
        let welcome = serde_json::json!({"type":"replay_hello","protocol":1,
            "incarnation":incarnation.simple().to_string(),"after":accepted.to_string()}).to_string() + "\n";
        timeout(Duration::from_secs(3), stream.write_all(welcome.as_bytes())).await??;
        accepted
    } else { i64::try_from(raw)? };
    let mut last_snapshot = None::<std::time::Instant>;
    loop {
        let due = last_snapshot.is_none_or(|t| t.elapsed() >= Duration::from_secs(1));
        let path = db.clone();
        let (snapshot, rows) = tokio::task::spawn_blocking(move || telemetry::replay_bound(&path, incarnation, cursor, due, v1)).await??;
        if let Some(snapshot) = snapshot {
            timeout(Duration::from_secs(3),stream.write_all(snapshot.as_bytes())).await??;
            timeout(Duration::from_secs(3),stream.write_all(b"\n")).await??;
            last_snapshot=Some(std::time::Instant::now());
        }
        if rows.is_empty() {
            let heartbeat = if v1 {
                serde_json::json!({"type":"heartbeat","incarnation":incarnation.simple().to_string()}).to_string() + "\n"
            } else { "{\"type\":\"heartbeat\"}\n".to_owned() };
            timeout(Duration::from_secs(3), stream.write_all(heartbeat.as_bytes())).await??;
            sleep(Duration::from_secs(1)).await;
        } else {
            for (id, json) in rows {
                timeout(Duration::from_secs(3), stream.write_all(json.as_bytes())).await??;
                timeout(Duration::from_secs(3), stream.write_all(b"\n")).await??;
                cursor = id;
            }
        }
    }
}

fn start_producer(name: Option<std::ffi::OsString>, subscriber: &str, subscriber_token: &str, wake: Arc<Notify>) -> Result<tokio::task::JoinHandle<Result<()>>> {
    let Some(name) = name else { return Ok(tokio::spawn(std::future::pending::<Result<()>>())); };
    #[cfg(not(unix))]
    {
        let _ = (name,subscriber,subscriber_token,wake);
        return Err("producer endpoint unavailable until Windows peer authorization is qualified".into());
    }
    #[cfg(unix)]
    {
        let name = name.into_string().map_err(|_| "producer endpoint must be UTF-8")?;
        atto_local_ui::endpoint::validate_parent(&name)?;
        if name == subscriber { return Err("producer and subscriber endpoints must differ".into()); }
        let token = std::env::var("ATTO_LOCALD_PRODUCER_TOKEN")?;
        if token == subscriber_token || token.len() != 32 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("producer requires its own 32-character random hexadecimal capability".into());
        }
        let listener = ListenerOptions::new().name(name.as_str().to_fs_name::<GenericFilePath>()?).create_tokio()?;
        let token = Arc::new(token.into_bytes());
        let permits = Arc::new(Semaphore::new(8));
        Ok(tokio::spawn(async move {
            loop {
                let stream = listener.accept().await?;
                if let Ok(permit) = permits.clone().try_acquire_owned() {
                    let token = token.clone();
                    let wake = wake.clone();
                    tokio::spawn(async move {
                        let _permit = permit;
                        let _ = producer_hint(stream,&token,&wake).await;
                    });
                }
            }
        }))
    }
}

// A hint is NOT the event itself and is NOT a durable acknowledgment.
// Only complete, committed JSONL records can change process registry state.
#[cfg(unix)]
async fn producer_hint(mut stream: Stream, token: &[u8], wake: &Notify) -> Result<()> {
    atto_local_ui::endpoint::require_same_user(&stream)?;
    let mut frame = [0u8; 33];
    timeout(Duration::from_secs(2),stream.read_exact(&mut frame)).await??;
    let diff = frame[..32].iter().zip(token.iter()).fold(0u8,|a,(l,r)|a|(*l ^ *r));
    if diff != 0 || !matches!(frame[32], 1 | 2 | 3) {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied,"invalid producer hint").into());
    }
    wake.notify_one();
    timeout(Duration::from_secs(2),stream.write_all(b"HINT\n")).await??;
    Ok(())
}
