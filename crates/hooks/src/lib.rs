//! Agent hook transport: `telar-hook` (called by agent CLIs) → unix socket → Telar.

pub mod install;

use std::io::Read;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Result;
use futures::channel::mpsc::{UnboundedReceiver, unbounded};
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
        None => dirs::data_dir().unwrap_or_else(std::env::temp_dir).join("Telar").join("telar.sock"),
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

/// Bind the socket and forward every message to the returned channel.
pub fn serve(path: &Path) -> Result<UnboundedReceiver<HookMessage>> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let _ = std::fs::remove_file(path);
    let listener = UnixListener::bind(path)?;
    let (tx, rx) = unbounded();
    std::thread::Builder::new().name("telar-hooks".into()).spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let mut buf = String::new();
            if stream.read_to_string(&mut buf).is_err() {
                continue;
            }
            for line in buf.lines().filter(|l| !l.trim().is_empty()) {
                match serde_json::from_str::<HookMessage>(line) {
                    Ok(msg) => {
                        if tx.unbounded_send(msg).is_err() {
                            return;
                        }
                    }
                    Err(e) => eprintln!("telar: invalid hook: {e}"),
                }
            }
        }
    })?;
    Ok(rx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::StreamExt;
    use std::io::Write;

    #[test]
    fn roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.sock");
        let mut rx = serve(&path).unwrap();
        let msg = HookMessage { term_id: 7, source: "claude".into(), event: serde_json::json!({"hook_event_name":"Stop"}) };
        let mut s = std::os::unix::net::UnixStream::connect(&path).unwrap();
        writeln!(s, "{}", serde_json::to_string(&msg).unwrap()).unwrap();
        drop(s);
        let got = futures::executor::block_on(rx.next()).unwrap();
        assert_eq!(got, msg);
    }
}
