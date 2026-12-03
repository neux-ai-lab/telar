//! Called by agent CLIs (Claude Code hooks, Codex `notify`, ...).
//! Must be fast, silent and always exit 0 so it never disturbs the agent.
//!
//!   telar-hook claude            (event JSON on stdin)
//!   telar-hook codex '<json>'    (event JSON as last argument)

use std::io::{IsTerminal, Read, Write};
use std::os::fd::AsRawFd;
#[cfg(test)]
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

fn main() {
    let _ = run();
    std::process::exit(0);
}

fn run() -> Option<()> {
    let term_id: i64 = std::env::var("TELAR_TERM_ID").ok()?.parse().ok()?;
    let sock = std::env::var("TELAR_SOCK").ok()?;
    let token = std::env::var(telarterm_hooks::ENV_TOKEN).ok()?;
    let mut args = std::env::args().skip(1);
    let source = args.next()?;
    let arg_json = args.last();

    let raw = match arg_json {
        Some(j) => j,
        None => {
            if std::io::stdin().is_terminal() {
                return None;
            }
            read_payload(&mut std::io::stdin().lock(), Duration::from_millis(300))?
        }
    };
    if raw.len() > telarterm_hooks::MAX_MESSAGE_BYTES {
        return None;
    }
    let event: serde_json::Value = serde_json::from_str(raw.trim()).ok()?;
    let msg =
        serde_json::json!({ "term_id": term_id, "token": token, "source": source, "event": event });

    let encoded = serde_json::to_string(&msg).ok()?;
    if encoded.len() > telarterm_hooks::MAX_MESSAGE_BYTES {
        return None;
    }
    let mut stream = telarterm_hooks::connect_with_timeout(
        std::path::Path::new(&sock),
        Duration::from_millis(300),
    )
    .ok()?;
    stream
        .set_write_timeout(Some(Duration::from_millis(300)))
        .ok()?;
    writeln!(stream, "{encoded}").ok()
}

fn read_payload(input: &mut (impl Read + AsRawFd), timeout: Duration) -> Option<String> {
    let deadline = Instant::now() + timeout;
    let mut bytes = Vec::new();
    loop {
        let remaining = deadline.checked_duration_since(Instant::now())?;
        let mut fd = libc::pollfd {
            fd: input.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: fd is one initialized pollfd borrowing the live input FD.
        let ready = unsafe { libc::poll(&mut fd, 1, remaining.as_millis().max(1) as i32) };
        if ready == 0 {
            return None;
        }
        if ready < 0 {
            if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return None;
        }
        let mut chunk = [0; 8192];
        let n = input.read(&mut chunk).ok()?;
        if n == 0 {
            return String::from_utf8(bytes).ok();
        }
        if bytes.len() + n > telarterm_hooks::MAX_MESSAGE_BYTES {
            return None;
        }
        bytes.extend_from_slice(&chunk[..n]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stdin_payload_has_a_total_deadline() {
        let (mut reader, _writer) = UnixStream::pair().unwrap();
        assert!(read_payload(&mut reader, Duration::from_millis(20)).is_none());
    }
    #[test]
    fn stdin_payload_reads_complete_utf8() {
        let (mut reader, mut writer) = UnixStream::pair().unwrap();
        writer.write_all("é".as_bytes()).unwrap();
        writer.shutdown(std::net::Shutdown::Write).unwrap();
        assert_eq!(
            read_payload(&mut reader, Duration::from_secs(1)).as_deref(),
            Some("é")
        );
    }
}
