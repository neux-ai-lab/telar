//! Exercise the actual hook executable and wire format, not a serializer stub.
use std::io::Read;
use std::os::unix::net::UnixListener;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use telarterm_hooks::{HookMessage, authorized, new_token};

#[test]
fn executable_sends_terminal_capability_and_event() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("wire.sock");
    let listener = UnixListener::bind(&path).unwrap();
    listener.set_nonblocking(true).unwrap();
    let token = new_token().unwrap();
    let status = Command::new(env!("CARGO_BIN_EXE_telar-hook"))
        .args(["claude", r#"{"hook_event_name":"Stop"}"#])
        .env("TELAR_TERM_ID", "9")
        .env("TELAR_SOCK", &path)
        .env("TELAR_HOOK_TOKEN", &token)
        .stdin(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut stream = loop {
        if let Ok((stream, _)) = listener.accept() {
            break stream;
        }
        assert!(Instant::now() < deadline, "hook client never connected");
        std::thread::sleep(Duration::from_millis(5));
    };
    // The executable has already exited, so its only stream is at EOF after
    // draining buffered bytes; no read deadline/socket option is needed here.
    let mut bytes = String::new();
    stream.read_to_string(&mut bytes).unwrap();
    let message: HookMessage = serde_json::from_str(bytes.trim()).unwrap();
    assert!(authorized(&token, &message.token));
    assert_eq!(message.term_id, 9);
    assert_eq!(message.source, "claude");
    assert_eq!(message.event["hook_event_name"], "Stop");
    assert!(!format!("{message:?}").contains(&token));
}
