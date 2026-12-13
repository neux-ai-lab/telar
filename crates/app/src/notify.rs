//! Bounded notification actor. The packaged app posts native macOS
//! notifications (UserNotifications), credited to Telar, whose clicks come back
//! as `telar://focus` URLs through `install_click_handler`. Unbundled builds
//! cannot use them and fall back to terminal-notifier or osascript; every such
//! subprocess is deadline-bound and reaped. Dropping the service cancels
//! active delivery and joins its worker.
#[cfg(target_os = "macos")]
mod native;

use std::io;
#[cfg(target_os = "macos")]
use std::sync::atomic::Ordering;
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
    /// `telar://` URL opened when the notification is clicked.
    pub open: Option<String>,
}

/// terminal-notifier arguments for unbundled builds. A click only brings Telar
/// forward: the binary is not an app LaunchServices can hand a URL to.
fn notifier_args(n: &Notification) -> Vec<String> {
    let mut args: Vec<String> = ["-title", &n.title, "-message", &n.body, "-group", &n.group]
        .map(str::to_owned)
        .into();
    args.extend(["-activate", BUNDLE_ID, "-sender", BUNDLE_ID].map(str::to_owned));
    args
}

/// True when running as the packaged app. Only an app bundle can post native
/// notifications (UserNotifications raises without one) and receive their clicks.
#[cfg(target_os = "macos")]
fn is_packaged() -> bool {
    objc2_foundation::NSBundle::mainBundle()
        .bundleIdentifier()
        .is_some_and(|id| id.to_string() == BUNDLE_ID)
}

#[cfg(not(target_os = "macos"))]
fn is_packaged() -> bool {
    false
}

/// Routes clicks on native notifications to `sender` as their `telar://focus`
/// URL. Call once on the main thread at startup; does nothing outside the
/// packaged app.
pub fn install_click_handler(sender: futures::channel::mpsc::UnboundedSender<String>) {
    #[cfg(target_os = "macos")]
    if is_packaged() {
        native::install_delegate(sender);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = sender;
}

/// True once, after macOS refused Telar's notifications (the user turned
/// them off or declined the prompt), so the app can say where to allow them.
pub fn take_denied_notice() -> bool {
    #[cfg(target_os = "macos")]
    {
        native::take_denied_notice()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

pub struct Service {
    sender: Option<SyncSender<Notification>>,
    cancel: Cancellation,
    worker: Option<JoinHandle<()>>,
}
impl Service {
    pub fn new() -> io::Result<Self> {
        #[cfg(target_os = "macos")]
        if is_packaged() {
            // Native posting does not block: no subprocess, nothing to cancel.
            return Self::start(|n, _| native::post(&n));
        }
        // Unbundled builds: terminal-notifier credits Telar and brings it
        // forward on click; osascript works everywhere but shows as Script Editor.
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
                    cmd.args(notifier_args(&n));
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
    pub fn send(&self, title: &str, body: &str, group: &str, open: Option<&str>) -> bool {
        self.sender.as_ref().is_some_and(|sender| {
            sender
                .try_send(Notification {
                    title: title.chars().take(1024).collect(),
                    body: body.chars().take(1024).collect(),
                    group: group.chars().take(64).collect(),
                    open: open.map(str::to_owned),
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

/// Plays the system "Glass" alert sound (main thread only, like all AppKit).
#[cfg(target_os = "macos")]
pub fn play_alert_sound() {
    use objc2_app_kit::NSSound;
    use objc2_foundation::NSString;
    if objc2::MainThreadMarker::new().is_none() {
        return;
    }
    // soundNamed: keeps the instance in AppKit's cache, so it can finish
    // playing after this handle is dropped.
    if let Some(sound) = NSSound::soundNamed(&NSString::from_str("Glass")) {
        sound.stop();
        sound.play();
    }
}

#[cfg(not(target_os = "macos"))]
pub fn play_alert_sound() {}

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
        assert!(service.send("title", "body", "g", None));
        receiver.recv_timeout(Duration::from_secs(2)).unwrap();
        for _ in 0..16 {
            assert!(service.send("title", "body", "g", None));
        }
        assert!(!service.send("overflow", "body", "g", None));
        drop(service);
    }

    fn note(open: Option<&str>) -> Notification {
        Notification {
            title: "Claude needs your input".into(),
            body: "Allow Bash?".into(),
            group: "telar-7".into(),
            open: open.map(str::to_owned),
        }
    }

    #[test]
    fn terminal_notifier_posts_as_telar() {
        let args = notifier_args(&note(Some("telar://focus?terminal=7&workspace=2")));
        assert!(!args.iter().any(|a| a == "-open"), "{args:?}");
        assert!(args.windows(2).any(|w| w == ["-sender", BUNDLE_ID]));
        assert!(args.windows(2).any(|w| w == ["-group", "telar-7"]));
    }
}
