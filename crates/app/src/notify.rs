//! Bounded notification actor. Every subprocess is deadline-bound and reaped;
//! dropping the service cancels active delivery and joins its worker.
use std::io;
use std::sync::mpsc::{self, SyncSender};
use std::thread::JoinHandle;
use std::time::Duration;
use telarterm_sys::command::{self, Cancellation};

type Notification = (String, String);
pub struct Service {
    sender: Option<SyncSender<Notification>>,
    cancel: Cancellation,
    worker: Option<JoinHandle<()>>,
}
impl Service {
    pub fn new() -> io::Result<Self> {
        Self::start(|(title, body), cancel| {
            let script = "on run argv\ndisplay notification (item 2 of argv) with title (item 1 of argv)\nend run";
            if command::run(
                std::process::Command::new("/usr/bin/osascript")
                    .args(["-e", script, "--", &title, &body]),
                Duration::from_secs(2),
                cancel,
            )
            .is_err()
            {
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
    pub fn send(&self, title: &str, body: &str) -> bool {
        self.sender.as_ref().is_some_and(|sender| {
            sender
                .try_send((
                    title.chars().take(1024).collect(),
                    body.chars().take(1024).collect(),
                ))
                .is_ok()
        })
    }
}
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
        assert!(service.send("title", "body"));
        receiver.recv_timeout(Duration::from_secs(2)).unwrap();
        for _ in 0..16 {
            assert!(service.send("title", "body"));
        }
        assert!(!service.send("overflow", "body"));
        drop(service);
    }
}
