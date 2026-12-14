use interprocess::local_socket::{tokio::{prelude::*, Stream}, GenericFilePath, ToFsName};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use std::io::Write;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let Some(config) = atto_local_ui::config::Config::load("atto-local-listen", include_str!("../../cli/listen.toml"), &["ATTO_LOCALD_SOCKET", "ATTO_LOCALD_AFTER", "ATTO_LOCALD_INCARNATION", "ATTO_LOCALD_RUNTIME_DIR", "ATTO_LOCALD_CHECKPOINT_DB", "ATTO_LOCALD_RECONNECT_ATTEMPTS"])? else { return Ok(()); };
    let runtime_dir = config.get("ATTO_LOCALD_RUNTIME_DIR");
    if runtime_dir.is_some() && config.get("ATTO_LOCALD_SOCKET").is_some() {
        return Err("runtime-dir is exclusive with explicit socket".into());
    }
    #[cfg(not(unix))]
    if runtime_dir.is_some() { return Err("generation discovery is Unix only".into()); }
    let token = std::env::var("ATTO_LOCALD_TOKEN")?;
    if token.len() != 32 || !token.bytes().all(|b| b.is_ascii_hexdigit()) { return Err("invalid token".into()); }
    let checkpoint_path=config.get("ATTO_LOCALD_CHECKPOINT_DB");
    let retries = config.get("ATTO_LOCALD_RECONNECT_ATTEMPTS")
        .unwrap_or_else(|| "0".into()).into_string().map_err(|_| "invalid reconnect attempts")?
        .parse::<u32>()?;
    if retries > 100 { return Err("reconnect attempts must be 0..=100".into()); }
    if retries != 0 && (checkpoint_path.is_none() || runtime_dir.is_none()) {
        return Err("reconnect requires checkpoint-db and managed runtime-dir".into());
    }
    if checkpoint_path.is_some() && (config.get("ATTO_LOCALD_AFTER").is_some() || config.get("ATTO_LOCALD_INCARNATION").is_some()) {
        return Err("checkpoint-db is exclusive with manual replay cursor/incarnation".into());
    }
    #[cfg(not(unix))]
    if checkpoint_path.is_some() { return Err("durable replay capture is Unix only".into()); }
    #[cfg(unix)]
    let mut capture=checkpoint_path.map(|p| atto_local_ui::replay_capture::Capture::open(&std::path::PathBuf::from(p))).transpose()?;
    let cursor = config.get("ATTO_LOCALD_AFTER").unwrap_or_else(|| "0".into()).into_string().map_err(|_| "invalid cursor")?.parse::<u64>()?;
    if cursor > i64::MAX as u64 { return Err("cursor outside SQLite row ID range".into()); }
    let expected = match config.get("ATTO_LOCALD_INCARNATION") {
        None => None,
        Some(value) => {
            let value = value.into_string().map_err(|_| "invalid incarnation")?;
            if value == "new" {
                if cursor != 0 { return Err("new replay requires cursor zero".into()); }
                Some(uuid::Uuid::nil())
            } else {
                let id = uuid::Uuid::parse_str(&value)?;
                if id.is_nil() || id.simple().to_string() != value { return Err("invalid incarnation".into()); }
                Some(id)
            }
        }
    };
    #[cfg(unix)]
    if retries != 0 {
        let root = std::path::PathBuf::from(runtime_dir.ok_or("missing runtime directory")?);
        return reconnect_capture(&root, &token, capture.as_mut().ok_or("missing capture")?, retries).await;
    }
    #[cfg(unix)]
    let socket = match runtime_dir { Some(p) => atto_local_ui::discovery::resolve(&std::path::PathBuf::from(p))?, None => config.required("ATTO_LOCALD_SOCKET")? };
    #[cfg(not(unix))]
    let socket = config.required("ATTO_LOCALD_SOCKET")?;
    atto_local_ui::endpoint::validate_parent(&socket)?;
    #[cfg(unix)]
    let (expected,cursor)=match capture.as_ref() {
        Some(c)=>{let (id,after)=c.resume();(Some(id),after)},
        None=>(expected,cursor),
    };
    let mut stream = Stream::connect(socket.as_str().to_fs_name::<GenericFilePath>()?).await?;
    #[cfg(unix)]
    atto_local_ui::endpoint::require_same_user(&stream)?;
    stream.write_all(token.as_bytes()).await?;
    if let Some(id) = expected {
        stream.write_all(&u64::MAX.to_be_bytes()).await?;
        stream.write_all(id.as_bytes()).await?;
    }
    stream.write_all(&cursor.to_be_bytes()).await?;
    #[cfg(unix)]
    if let Some(c)=capture.as_mut() { return capture_stream(&mut stream,c).await; }
    let mut buffer = [0u8; 8192];
    loop {
        let n = stream.read(&mut buffer).await?;
        if n == 0 { return Ok(()); }
        std::io::stdout().write_all(&buffer[..n])?;
        std::io::stdout().flush()?;
    }
}

#[cfg(unix)]
async fn capture_stream(stream:&mut Stream,capture:&mut atto_local_ui::replay_capture::Capture)
    -> Result<(),Box<dyn std::error::Error+Send+Sync>> {
    use atto_local_ui::replay_capture::MAX_FRAME;
    use std::time::Duration;
    let mut pending=Vec::new();
    let mut buf=[0u8;8192];
    loop {
        let n=tokio::time::timeout(Duration::from_secs(10),stream.read(&mut buf)).await??;
        if n==0 {
            if !pending.is_empty() { return Err("truncated replay frame".into()); }
            return capture.finish();
        }
        for &byte in &buf[..n] {
            if byte==b'\n' {
                capture.consume(&pending)?;
                pending.clear();
            } else {
                if pending.len()>=MAX_FRAME { return Err("capture frame budget exceeded".into()); }
                pending.push(byte);
            }
        }
    }
}

#[cfg(unix)]
#[derive(Debug)]
enum RetryOutcome {
    Transport,
    Fatal(Box<dyn std::error::Error+Send+Sync>),
}

#[cfg(unix)]
fn temporary(e: &std::io::Error) -> bool {
    use std::io::ErrorKind::*;
    matches!(e.kind(), NotFound | ConnectionRefused | ConnectionReset |
        ConnectionAborted | BrokenPipe | TimedOut | UnexpectedEof)
}

#[cfg(unix)]
async fn reconnect_capture(root: &std::path::Path, token: &str,
    capture: &mut atto_local_ui::replay_capture::Capture, retries:u32)
    -> Result<(),Box<dyn std::error::Error+Send+Sync>>
{
    use std::time::Duration;
    for attempt in 0..=retries {
        if attempt != 0 {
            // Total budget, never reset by a short-lived successful handshake.
            let delay=100u64 << (attempt-1).min(5);
            tokio::time::sleep(Duration::from_millis(delay)).await;
        }
        capture.prepare_connection()?;
        match capture_attempt(root,token,capture).await {
            RetryOutcome::Fatal(e)=>return Err(e),
            RetryOutcome::Transport=>{}
        }
    }
    Err("capture reconnect budget exhausted".into())
}

#[cfg(unix)]
async fn capture_attempt(root:&std::path::Path,token:&str,
    capture:&mut atto_local_ui::replay_capture::Capture) -> RetryOutcome
{
    use atto_local_ui::replay_capture::MAX_FRAME;
    use std::time::Duration;
    let socket=match atto_local_ui::discovery::resolve(root) {
        Ok(s)=>s, Err(e) if temporary(&e)=>return RetryOutcome::Transport,
        Err(e)=>return RetryOutcome::Fatal(e.into()),
    };
    if let Err(e)=atto_local_ui::endpoint::validate_parent(&socket) {
        return RetryOutcome::Fatal(e.into());
    }
    let name=match socket.as_str().to_fs_name::<GenericFilePath>() {
        Ok(n)=>n, Err(e)=>return RetryOutcome::Fatal(e.into()),
    };
    let mut stream=match tokio::time::timeout(Duration::from_secs(3),Stream::connect(name)).await {
        Ok(Ok(s))=>s, Ok(Err(e)) if temporary(&e)=>return RetryOutcome::Transport,
        Ok(Err(e))=>return RetryOutcome::Fatal(e.into()), Err(_)=>return RetryOutcome::Transport,
    };
    if let Err(e)=atto_local_ui::endpoint::require_same_user(&stream) {
        return RetryOutcome::Fatal(e.into());
    }
    let (epoch,after)=capture.resume();
    let mut hello=Vec::with_capacity(64);
    hello.extend_from_slice(token.as_bytes());
    hello.extend_from_slice(&u64::MAX.to_be_bytes());
    hello.extend_from_slice(epoch.as_bytes());
    hello.extend_from_slice(&after.to_be_bytes());
    // An established peer that never returns an authenticated welcome is
    // ambiguous (wrong token, incompatible cursor, or crash). Fail closed.
    match tokio::time::timeout(Duration::from_secs(3),stream.write_all(&hello)).await {
        Ok(Ok(()))=>{}, Ok(Err(e))=>return RetryOutcome::Fatal(e.into()),
        Err(e)=>return RetryOutcome::Fatal(e.into()),
    }
    let mut pending=Vec::new();
    let mut buf=[0u8;8192];
    let mut deadline=tokio::time::Instant::now()+Duration::from_secs(10);
    loop {
        let n=match tokio::time::timeout_at(deadline,stream.read(&mut buf)).await {
            Ok(Ok(n)) if n>0=>n,
            Ok(Ok(_)) if capture.connected()=>return RetryOutcome::Transport,
            Ok(Err(e)) if capture.connected() && temporary(&e)=>return RetryOutcome::Transport,
            Err(_) if capture.connected()=>return RetryOutcome::Transport,
            Ok(Ok(_))=>return RetryOutcome::Fatal("disconnect before replay welcome".into()),
            Ok(Err(e))=>return RetryOutcome::Fatal(e.into()),
            Err(e)=>return RetryOutcome::Fatal(e.into()),
        };
        for &byte in &buf[..n] {
            if byte==b'\n' {
                if let Err(e)=capture.consume(&pending) { return RetryOutcome::Fatal(e); }
                pending.clear();
                // Bound time to complete each frame, not just inter-byte idle time.
                deadline=tokio::time::Instant::now()+Duration::from_secs(10);
            } else {
                if pending.len()>=MAX_FRAME { return RetryOutcome::Fatal("capture frame budget exceeded".into()); }
                pending.push(byte);
            }
        }
    }
}
