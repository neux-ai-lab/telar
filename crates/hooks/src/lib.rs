//! Agent hook transport: `telar-hook` (called by agent CLIs) → unix socket → Telar.

pub mod install;
mod server;
pub mod telemetry;

pub use server::{HookServer, MAX_MESSAGE_BYTES, serve};

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const ENV_TERM_ID: &str = "TELAR_TERM_ID";
pub const ENV_TOKEN: &str = "TELAR_HOOK_TOKEN";
pub const ENV_SOCK: &str = "TELAR_SOCK";

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct HookMessage {
    pub term_id: i64,
    #[serde(default)]
    pub token: String,
    /// "claude" | "codex" | "opencode"
    pub source: String,
    pub event: Value,
}

/// Bound connection establishment as well as subsequent hook reads/writes.
pub fn connect_with_timeout(
    path: &std::path::Path,
    timeout: std::time::Duration,
) -> std::io::Result<std::os::unix::net::UnixStream> {
    let socket = socket2::Socket::new(socket2::Domain::UNIX, socket2::Type::STREAM, None)?;
    socket.connect_timeout(&socket2::SockAddr::unix(path)?, timeout)?;
    let fd: std::os::fd::OwnedFd = socket.into();
    Ok(fd.into())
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

impl std::fmt::Debug for HookMessage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HookMessage")
            .field("term_id", &self.term_id)
            .field("source", &self.source)
            .finish_non_exhaustive()
    }
}

/// Fresh capability for each spawned PTY, never persisted or printed.
pub fn new_token() -> std::io::Result<String> {
    use std::io::Read;
    let mut bytes = [0u8; 32];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

pub fn authorized(expected: &str, supplied: &str) -> bool {
    expected.len() == 64
        && supplied.len() == 64
        && expected
            .bytes()
            .zip(supplied.bytes())
            .fold(0u8, |diff, (a, b)| diff | (a ^ b))
            == 0
}

#[cfg(test)]
mod auth_tests {
    use super::*;
    #[test]
    fn capabilities_are_fresh_and_fail_closed() {
        let first = new_token().unwrap();
        let second = new_token().unwrap();
        assert_ne!(first, second);
        assert!(authorized(&first, &first));
        assert!(!authorized(&first, &second));
        assert!(!authorized(&first, ""));
        assert!(!authorized("", ""));
        let msg = HookMessage {
            term_id: 1,
            token: first.clone(),
            source: "claude".into(),
            event: serde_json::Value::Null,
        };
        assert!(!format!("{msg:?}").contains(&first));
    }
}
