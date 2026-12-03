//! Called by agent CLIs (Claude Code hooks, Codex `notify`, ...).
//! Must be fast, silent and always exit 0 so it never disturbs the agent.
//!
//!   telar-hook claude            (event JSON on stdin)
//!   telar-hook codex '<json>'    (event JSON as last argument)

use std::io::{IsTerminal, Read, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

fn main() {
    let _ = run();
    std::process::exit(0);
}

fn run() -> Option<()> {
    let term_id: i64 = std::env::var("TELAR_TERM_ID").ok()?.parse().ok()?;
    let sock = std::env::var("TELAR_SOCK").ok()?;
    let mut args = std::env::args().skip(1);
    let source = args.next()?;
    let arg_json = args.last();

    let raw = match arg_json {
        Some(j) => j,
        None => {
            let mut s = String::new();
            if !std::io::stdin().is_terminal() {
                std::io::stdin()
                    .take(telarterm_hooks::MAX_MESSAGE_BYTES as u64 + 1)
                    .read_to_string(&mut s)
                    .ok()?;
            }
            s
        }
    };
    if raw.len() > telarterm_hooks::MAX_MESSAGE_BYTES {
        return None;
    }
    let event: serde_json::Value =
        serde_json::from_str(raw.trim()).unwrap_or(serde_json::Value::Null);
    let msg = serde_json::json!({ "term_id": term_id, "source": source, "event": event });

    let encoded = serde_json::to_string(&msg).ok()?;
    if encoded.len() > telarterm_hooks::MAX_MESSAGE_BYTES {
        return None;
    }
    let mut stream = UnixStream::connect(sock).ok()?;
    stream
        .set_write_timeout(Some(Duration::from_millis(300)))
        .ok()?;
    writeln!(stream, "{encoded}").ok()
}
