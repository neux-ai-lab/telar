//! Bounded notification actor. Every subprocess is deadline-bound and reaped;
//! dropping the service cancels active delivery and joins its worker.
use std::io;
use std::sync::mpsc::{self, SyncSender};
use std::thread::JoinHandle;
use std::time::Duration;
use telarterm_sys::command::{self, Cancellation};

/// Bundle identifier of the packaged app (scripts/package-macos.sh).
const BUNDLE_ID: &str = "ai.neux.telar";

#[derive(Clone, Debug, PartialEq)]
pub struct Notification {
    pub title: String,
    pub body: String,
    /// Replaces an earlier notification with the same group instead of stacking.
    pub group: String,
}

pub struct Service {
    sender: Option<SyncSender<Notification>>,
    cancel: Cancellation,
    worker: Option<JoinHandle<()>>,
}
impl Service {
    pub fn new() -> io::Result<Self> {
        // terminal-notifier credits Telar and brings it forward on click;
        // osascript works everywhere but shows as Script Editor.
        let notifier = [
            "/opt/homebrew/bin/terminal-notifier",
            "/usr/local/bin/terminal-notifier",
        ]
        .into_iter()
        .map(std::path::PathBuf::from)
        .find(|path| path.is_file());
        Self::start(move |n, cancel| {
            let mut cmd = match &notifier {
                Some(bin) => {
                    let mut cmd = std::process::Command::new(bin);
                    cmd.args(["-title", &n.title, "-message", &n.body, "-group", &n.group])
                        .args(["-activate", BUNDLE_ID, "-sender", BUNDLE_ID]);
                    cmd
                }
                None => {
                    let script = "on run argv\ndisplay notification (item 2 of argv) with title (item 1 of argv)\nend run";
                    let mut cmd = std::process::Command::new("/usr/bin/osascript");
                    cmd.args(["-e", script, "--", &n.title, &n.body]);
                    cmd
                }
            };
            if command::run(&mut cmd, Duration::from_secs(2), cancel).is_err() {
                eprintln!("telar: notification delivery failed or was cancelled");
            }
        })
    }
    fn start(deliver: impl Fn(Notification, &Cancellation) + Send + 'static) -> io::Result<Self> {
        let (sender, receiver) = mpsc::sync_channel(16);
        let cancel = Cancellation::default();
        let worker_cancel = cancel.clone();
        let worker = std::thread::Builder::new()
            .name("telar-notifications".into())
            .spawn(move || {
                while let Ok(notification) = receiver.recv() {
                    if worker_cancel.is_cancelled() {
                        break;
                    }
                    deliver(notification, &worker_cancel);
                }
            })?;
        Ok(Self {
            sender: Some(sender),
            cancel,
            worker: Some(worker),
        })
    }
    pub fn send(&self, title: &str, body: &str, group: &str) -> bool {
        self.sender.as_ref().is_some_and(|sender| {
            sender
                .try_send(Notification {
                    title: title.chars().take(1024).collect(),
                    body: body.chars().take(1024).collect(),
                    group: group.chars().take(64).collect(),
                })
                .is_ok()
        })
    }
}
/// Bounces the Dock icon once (or until Telar is focused when `critical`).
#[cfg(target_os = "macos")]
pub fn request_attention(critical: bool) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSRequestUserAttentionType};
    let Some(main_thread) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(main_thread);
    let kind = if critical {
        NSRequestUserAttentionType::CriticalRequest
    } else {
        NSRequestUserAttentionType::InformationalRequest
    };
    app.requestUserAttention(kind);
}

#[cfg(not(target_os = "macos"))]
pub fn request_attention(_critical: bool) {}

impl Drop for Service {
    fn drop(&mut self) {
        self.cancel.cancel();
        self.sender.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saturation_is_bounded_and_shutdown_cancels_active_delivery() {
        let (entered, receiver) = mpsc::channel();
        let service = Service::start(move |_, cancel| {
            entered.send(()).unwrap();
            while !cancel.is_cancelled() {
                std::thread::sleep(Duration::from_millis(1));
            }
        })
        .unwrap();
        assert!(service.send("title", "body", "g"));
        receiver.recv_timeout(Duration::from_secs(2)).unwrap();
        for _ in 0..16 {
            assert!(service.send("title", "body", "g"));
        }
        assert!(!service.send("overflow", "body", "g"));
        drop(service);
    }
}
