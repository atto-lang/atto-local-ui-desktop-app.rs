use interprocess::local_socket::{tokio::{prelude::*, Stream}, GenericFilePath, ToFsName};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use std::io::Write;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let Some(config) = atto_local_ui::config::Config::load("atto-local-listen", include_str!("../../cli/listen.toml"), &["ATTO_LOCALD_SOCKET", "ATTO_LOCALD_AFTER"])? else { return Ok(()); };
    let socket = config.required("ATTO_LOCALD_SOCKET")?;
    atto_local_ui::endpoint::validate_parent(&socket)?;
    let token = std::env::var("ATTO_LOCALD_TOKEN")?;
    if token.len() != 32 || !token.bytes().all(|b| b.is_ascii_hexdigit()) { return Err("invalid token".into()); }
    let cursor = config.get("ATTO_LOCALD_AFTER").unwrap_or_else(|| "0".into()).into_string().map_err(|_| "invalid cursor")?.parse::<u64>()?;
    let mut stream = Stream::connect(socket.as_str().to_fs_name::<GenericFilePath>()?).await?;
    #[cfg(unix)]
    atto_local_ui::endpoint::require_same_user(&stream)?;
    stream.write_all(token.as_bytes()).await?;
    stream.write_all(&cursor.to_be_bytes()).await?;
    let mut buffer = [0u8; 8192];
    loop {
        let n = stream.read(&mut buffer).await?;
        if n == 0 { return Ok(()); }
        std::io::stdout().write_all(&buffer[..n])?;
        std::io::stdout().flush()?;
    }
}
