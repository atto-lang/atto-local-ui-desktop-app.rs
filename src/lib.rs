pub mod config;
pub mod endpoint;

#[cfg(feature = "browser-preview")]
mod browser;
#[cfg(feature = "browser-preview")]
pub use browser::{app, AppState};
