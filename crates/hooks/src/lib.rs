//! Agent hook transport: `telar-hook` (called by agent CLIs) → unix socket → Telar.

pub mod install;
mod server;

pub use server::{HookServer, MAX_MESSAGE_BYTES, serve};

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const ENV_TERM_ID: &str = "TELAR_TERM_ID";
pub const ENV_SOCK: &str = "TELAR_SOCK";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct HookMessage {
    pub term_id: i64,
    /// "claude" | "codex" | "opencode"
    pub source: String,
    pub event: Value,
}

pub fn default_socket_path() -> PathBuf {
    let preferred = match std::env::var_os("TELAR_DATA_DIR") {
        Some(d) => PathBuf::from(d).join("telar.sock"),
        None => dirs::data_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("Telar")
            .join("telar.sock"),
    };
    // sockaddr_un.sun_path is 104 bytes on macOS.
    if preferred.as_os_str().len() < 100 {
        return preferred;
    }
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    preferred.hash(&mut h);
    std::env::temp_dir().join(format!("telar-{:x}.sock", h.finish()))
}
