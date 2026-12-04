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
    let mut event: serde_json::Value = serde_json::from_str(raw.trim()).ok()?;
    telarterm_hooks::telemetry::enrich(&source, &mut event);
    let (source, event) = if source == "claude-statusline" {
        ("claude".to_owned(), claude_statusline(&event))
    } else {
        (source, event)
    };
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

fn claude_statusline(event: &serde_json::Value) -> serde_json::Value {
    let quota = |window: &str| {
        serde_json::json!({
            "used_percentage": event["rate_limits"][window]["used_percentage"].as_f64(),
            "resets_at": event["rate_limits"][window]["resets_at"].as_u64(),
        })
    };
    serde_json::json!({
        "hook_event_name": "TelarUsage",
        "session_id": event["session_id"].as_str(),
        "cwd": event["workspace"]["current_dir"].as_str().or_else(|| event["cwd"].as_str()),
        "context_remaining": event["context_window"]["remaining_percentage"].as_f64().or_else(||
            event["context_window"]["used_percentage"].as_f64().filter(|v| (0.0..=100.0).contains(v)).map(|v| 100.0 - v)
        ),
        "model": event["model"]["display_name"].as_str(),
        "context_tokens": event["context_window"]["total_input_tokens"].as_u64(),
        "context_capacity": event["context_window"]["context_window_size"].as_u64(),
        "output_tokens": event["context_window"]["total_output_tokens"].as_u64(),
        "cached_input_tokens": event["context_window"]["current_usage"]["cache_read_input_tokens"].as_u64(),
        "cost_usd": event["cost"]["total_cost_usd"].as_f64(),
        "one_day": quota("one_day"),
        "five_hour": quota("five_hour"),
        "seven_day": quota("seven_day"),
    })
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
    fn claude_status_line_only_forwards_known_fields() {
        let event = claude_statusline(&serde_json::json!({
            "session_id": "current", "workspace": { "current_dir": "/repo" },
            "transcript_path": "/private/transcript",
            "context_window": { "used_percentage": 30 },
            "rate_limits": { "five_hour": { "used_percentage": 20 } }
        }));
        assert_eq!(event["context_remaining"], 70.0);
        assert_eq!(event["five_hour"]["used_percentage"], 20.0);
        assert!(event["seven_day"]["used_percentage"].is_null());
        assert!(!event.to_string().contains("/private/transcript"));
    }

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
