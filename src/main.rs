use std::{net::Ipv4Addr, path::PathBuf, sync::Arc};
use atto_local_ui::{app, AppState};
use tokio::net::TcpListener;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let Some(config) = atto_local_ui::config::Config::load("atto-local-ui", include_str!("../cli/ui.toml"), &["ATTO_UI_DB", "ATTO_UI_INDEX"])? else { return Ok(()); };
    let db = PathBuf::from(config.get("ATTO_UI_DB").unwrap_or_else(|| ".atto/index/static.sqlite".into())).canonicalize()?;
    if !db.is_file() {
        return Err("ATTO_UI_DB must name an existing regular file".into());
    }
    let index = match config.get("ATTO_UI_INDEX") {
        Some(path) => {
            let path = PathBuf::from(path).canonicalize()?;
            if !path.is_file() {
                return Err("ATTO_UI_INDEX must name an existing executable".into());
            }
            path
        }
        None => PathBuf::from("atto-index"),
    };
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let host = listener.local_addr()?.to_string();
    let session = uuid::Uuid::new_v4().simple().to_string();
    let state = Arc::new(AppState::new(db, index));
    eprintln!("Open http://{host}/{session}/ in your browser (private session URL; do not share).");
    axum::serve(listener, app(state, &host, &session))
        .with_graceful_shutdown(async { let _ = tokio::signal::ctrl_c().await; })
        .await?;
    Ok(())
}
