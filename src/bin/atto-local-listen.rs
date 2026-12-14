use interprocess::local_socket::{tokio::{prelude::*, Stream}, GenericFilePath, ToFsName};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use std::io::Write;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let Some(config) = atto_local_ui::config::Config::load("atto-local-listen", include_str!("../../cli/listen.toml"), &["ATTO_LOCALD_SOCKET", "ATTO_LOCALD_AFTER", "ATTO_LOCALD_INCARNATION", "ATTO_LOCALD_RUNTIME_DIR", "ATTO_LOCALD_CHECKPOINT_DB"])? else { return Ok(()); };
    let runtime_dir = config.get("ATTO_LOCALD_RUNTIME_DIR");
    if runtime_dir.is_some() && config.get("ATTO_LOCALD_SOCKET").is_some() {
        return Err("runtime-dir is exclusive with explicit socket".into());
    }
    #[cfg(not(unix))]
    if runtime_dir.is_some() { return Err("generation discovery is Unix only".into()); }
    #[cfg(unix)]
    let socket = match runtime_dir { Some(p) => atto_local_ui::discovery::resolve(&std::path::PathBuf::from(p))?, None => config.required("ATTO_LOCALD_SOCKET")? };
    #[cfg(not(unix))]
    let socket = config.required("ATTO_LOCALD_SOCKET")?;
    atto_local_ui::endpoint::validate_parent(&socket)?;
    let token = std::env::var("ATTO_LOCALD_TOKEN")?;
    if token.len() != 32 || !token.bytes().all(|b| b.is_ascii_hexdigit()) { return Err("invalid token".into()); }
    let checkpoint_path=config.get("ATTO_LOCALD_CHECKPOINT_DB");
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
