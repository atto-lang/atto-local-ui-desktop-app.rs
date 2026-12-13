#[path = "../telemetry.rs"]
mod telemetry;

use interprocess::local_socket::{
    tokio::{prelude::*, Stream},
    GenericFilePath, ListenerOptions, ToFsName,
};
use std::{io, path::PathBuf, sync::Arc, time::Duration};
use tokio::{io::{AsyncReadExt, AsyncWriteExt}, sync::Semaphore, time::{sleep, timeout}};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[tokio::main]
async fn main() -> Result<()> {
    let Some(config) = atto_local_ui::config::Config::load("atto-locald", include_str!("../../cli/locald.toml"), &["ATTO_LOCALD_LOG", "ATTO_LOCALD_DB", "ATTO_LOCALD_SOCKET"])? else { return Ok(()); };
    let log = PathBuf::from(config.required("ATTO_LOCALD_LOG")?).canonicalize()?;
    if !log.is_file() && !log.is_dir() { return Err("log must be an existing file or spool directory".into()); }
    let db = PathBuf::from(config.required("ATTO_LOCALD_DB")?);
    let socket = config.required("ATTO_LOCALD_SOCKET")?;
    atto_local_ui::endpoint::validate_parent(&socket)?;
    let token = std::env::var("ATTO_LOCALD_TOKEN")?;
    if token.len() != 32 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("ATTO_LOCALD_TOKEN must be 32 random hexadecimal characters".into());
    }
    // The operator must provision a private user-owned directory/pipe ACL.
    // Never overwrite a socket owned by another running process.
    let listener = ListenerOptions::new().name(socket.as_str().to_fs_name::<GenericFilePath>()?).create_tokio()?;
    // Initialize before accepting any replay clients.
    telemetry::ingest_spool(&db, &log)?;
    let token = Arc::new(token.into_bytes());
    let permits = Arc::new(Semaphore::new(8));
    let ingest_db = db.clone();
    let mut ingest = tokio::spawn(async move {
        let mut after = String::new();
        loop {
            let log = log.clone();
            let db = ingest_db.clone();
            after = tokio::task::spawn_blocking(move || {
                telemetry::ingest_spool(&db,&log)?;
                telemetry::reconcile_processes(&db,&mut after)?;
                Ok::<_, Box<dyn std::error::Error + Send + Sync>>(after)
            }).await??;
            sleep(Duration::from_millis(250)).await;
        }
        #[allow(unreachable_code)]
        Ok::<(), Box<dyn std::error::Error + Send + Sync>>(())
    });
    loop {
        tokio::select! {
            result = &mut ingest => { result??; return Err("ingestion stopped".into()); }
            signal = tokio::signal::ctrl_c() => { signal?; ingest.abort(); return Ok(()); }
            connection = listener.accept() => {
                let stream = connection?;
                if let Ok(permit) = permits.clone().try_acquire_owned() {
                    let db = db.clone();
                    let token = token.clone();
                    tokio::spawn(async move {
                        let _permit = permit;
                        let _ = subscribe(stream, db, token).await;
                    });
                }
            }
        }
    }
}

async fn subscribe(mut stream: Stream, db: PathBuf, token: Arc<Vec<u8>>) -> Result<()> {
    #[cfg(unix)]
    atto_local_ui::endpoint::require_same_user(&stream)?;
    // Protocol v0: 32 token bytes + unsigned big-endian 64-bit last-seen ID.
    let mut hello = [0u8; 40];
    timeout(Duration::from_secs(3), stream.read_exact(&mut hello)).await??;
    let diff = hello[..32].iter().zip(token.iter()).fold(0u8, |a, (l, r)| a | (*l ^ *r));
    if diff != 0 { return Err(io::Error::new(io::ErrorKind::PermissionDenied, "invalid session").into()); }
    let mut cursor = i64::try_from(u64::from_be_bytes(hello[32..].try_into()?))?;
    loop {
        let path = db.clone();
        let rows = tokio::task::spawn_blocking(move || telemetry::replay(&path, cursor)).await??;
        if rows.is_empty() {
            timeout(Duration::from_secs(3), stream.write_all(b"{\"type\":\"heartbeat\"}\n")).await??;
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
