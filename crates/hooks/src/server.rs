//! Bounded, private Unix transport with an explicitly owned worker lifetime.

use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::Result;
use futures::channel::mpsc::{self, Receiver, Sender};

use crate::HookMessage;

pub const MAX_MESSAGE_BYTES: usize = 256 * 1024;
const QUEUE_CAPACITY: usize = 64;
const POLL_INTERVAL: Duration = Duration::from_millis(10);
const READ_DEADLINE: Duration = Duration::from_secs(2);

/// Stops and joins the worker on drop, including when the consumer is slow.
/// The socket pathname is owned exclusively until this guard is dropped.
#[derive(Debug)]
pub struct HookServer {
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    path: PathBuf,
    identity: (u64, u64),
    _lock: InstanceLock,
}

impl Drop for HookServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        if std::fs::symlink_metadata(&self.path)
            .is_ok_and(|metadata| (metadata.dev(), metadata.ino()) == self.identity)
        {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// The instance's exclusive lock, released on drop. Closing the file is not
/// enough: a child being spawned holds a copy of it until it execs, and the
/// lock would live on in that copy.
#[derive(Debug)]
struct InstanceLock(std::fs::File);

impl Drop for InstanceLock {
    fn drop(&mut self) {
        // SAFETY: flock borrows an owned live FD.
        unsafe { libc::flock(self.0.as_raw_fd(), libc::LOCK_UN) };
    }
}

/// Exclusively lock an instance before recovering an owned, refused stale
/// socket. Never unlink live listeners, symlinks or ordinary files.
pub fn serve(path: &Path) -> Result<(HookServer, Receiver<HookMessage>)> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let lock_path = path.with_extension("sock.lock");
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(lock_path)?;
    let metadata = lock.metadata()?;
    // SAFETY: geteuid has no preconditions; flock borrows an owned live FD.
    anyhow::ensure!(
        metadata.is_file() && metadata.uid() == unsafe { libc::geteuid() },
        "invalid instance lock owner or type"
    );
    anyhow::ensure!(
        unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0,
        "another Telar instance owns this data directory"
    );
    let lock = InstanceLock(lock);
    if let Ok(metadata) = std::fs::symlink_metadata(path) {
        anyhow::ensure!(
            metadata.file_type().is_socket() && metadata.uid() == unsafe { libc::geteuid() },
            "refusing to replace non-owned socket path"
        );
        match crate::connect_with_timeout(path, Duration::from_millis(100)) {
            Err(err) if err.kind() == io::ErrorKind::ConnectionRefused => {
                std::fs::remove_file(path)?
            }
            _ => anyhow::bail!("another listener owns the hook socket"),
        }
    }
    let listener = UnixListener::bind(path)?;
    let metadata = std::fs::symlink_metadata(path)?;
    let mut server = HookServer {
        stop: Arc::new(AtomicBool::new(false)),
        worker: None,
        path: path.to_path_buf(),
        identity: (metadata.dev(), metadata.ino()),
        _lock: lock,
    };
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    listener.set_nonblocking(true)?;
    let (tx, rx) = mpsc::channel(QUEUE_CAPACITY);
    let stop = server.stop.clone();
    server.worker = Some(
        thread::Builder::new()
            .name("telar-hooks".into())
            .spawn(move || {
                run(listener, tx, &stop);
            })?,
    );
    Ok((server, rx))
}

fn run(listener: UnixListener, mut tx: Sender<HookMessage>, stop: &AtomicBool) {
    while !stop.load(Ordering::Acquire) && !tx.is_closed() {
        match listener.accept() {
            Ok((stream, _)) => {
                match read_message(stream, stop) {
                    Ok(Some(msg)) => {
                        // Preserve order and apply backpressure rather than allocating
                        // an unbounded queue or silently dropping state transitions.
                        let mut pending = msg;
                        loop {
                            if stop.load(Ordering::Acquire) || tx.is_closed() {
                                return;
                            }
                            match tx.try_send(pending) {
                                Ok(()) => break,
                                Err(err) if err.is_full() => {
                                    pending = err.into_inner();
                                    thread::sleep(POLL_INTERVAL);
                                }
                                Err(_) => return,
                            }
                        }
                    }
                    Ok(None) => {}
                    Err(err) => eprintln!("telar: rejected hook message: {err}"),
                }
            }
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => thread::sleep(POLL_INTERVAL),
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => {
                eprintln!("telar: hook listener failed: {err}");
                return;
            }
        }
    }
}

fn read_message(mut stream: UnixStream, stop: &AtomicBool) -> Result<Option<HookMessage>> {
    stream.set_nonblocking(true)?;
    let deadline = Instant::now() + READ_DEADLINE;
    let mut bytes = Vec::new();
    let mut chunk = [0; 8192];
    while !stop.load(Ordering::Acquire) {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                let end = chunk[..n].iter().position(|b| *b == b'\n');
                let len = end.unwrap_or(n);
                anyhow::ensure!(bytes.len() + len <= MAX_MESSAGE_BYTES, "message too large");
                bytes.extend_from_slice(&chunk[..len]);
                if end.is_some() {
                    break;
                }
            }
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => thread::sleep(POLL_INTERVAL),
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err.into()),
        }
        anyhow::ensure!(Instant::now() < deadline, "message read deadline exceeded");
    }
    if stop.load(Ordering::Acquire) || bytes.is_empty() {
        return Ok(None);
    }
    Ok(Some(serde_json::from_slice(&bytes)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::StreamExt;
    use std::io::Write;

    fn message() -> HookMessage {
        HookMessage {
            term_id: 7,
            token: "test".into(),
            source: "claude".into(),
            event: serde_json::json!({"hook_event_name":"Stop"}),
        }
    }

    fn receive(rx: &mut Receiver<HookMessage>) -> HookMessage {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if let Ok(msg) = rx.try_recv() {
                return msg;
            }
            assert!(Instant::now() < deadline, "hook receive timed out");
            thread::sleep(POLL_INTERVAL);
        }
    }

    #[test]
    fn roundtrip_does_not_wait_for_client_eof() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.sock");
        let (server, mut rx) = serve(&path).unwrap();
        let mut stream = UnixStream::connect(&path).unwrap();
        writeln!(stream, "{}", serde_json::to_string(&message()).unwrap()).unwrap();
        assert_eq!(receive(&mut rx), message());
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        drop(server);
        assert!(!path.exists());
        assert!(futures::executor::block_on(rx.next()).is_none());
    }

    /// A copy of the descriptor is what a child holds between fork and exec.
    #[test]
    fn dropping_the_server_frees_the_lock_despite_inherited_copies() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.sock");
        let (server, _rx) = serve(&path).unwrap();
        let _inherited = server._lock.0.try_clone().unwrap();
        assert!(serve(&path).is_err(), "still owned");
        drop(server);
        assert!(serve(&path).is_ok());
    }

    #[test]
    fn recovers_stale_socket_but_not_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.sock");
        drop(UnixListener::bind(&path).unwrap());
        let (server, _rx) = serve(&path).unwrap();
        assert!(serve(&path).is_err());
        drop(server);
        let file = dir.path().join("file");
        std::fs::write(&file, "keep").unwrap();
        std::os::unix::fs::symlink(&file, &path).unwrap();
        assert!(serve(&path).is_err());
        assert_eq!(std::fs::read_to_string(file).unwrap(), "keep");
    }

    #[test]
    fn cleanup_does_not_remove_a_replacement_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.sock");
        let (server, _rx) = serve(&path).unwrap();
        std::fs::rename(&path, dir.path().join("moved.sock")).unwrap();
        std::fs::write(&path, "keep").unwrap();
        drop(server);
        assert_eq!(std::fs::read_to_string(path).unwrap(), "keep");
    }

    #[test]
    fn refuses_to_replace_existing_socket_or_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.sock");
        let (_server, mut rx) = serve(&path).unwrap();
        assert!(serve(&path).is_err());
        let mut stream = UnixStream::connect(&path).unwrap();
        writeln!(stream, "{}", serde_json::to_string(&message()).unwrap()).unwrap();
        assert_eq!(receive(&mut rx), message());
        let file = dir.path().join("file");
        std::fs::write(&file, "keep").unwrap();
        assert!(serve(&file).is_err());
        assert_eq!(std::fs::read_to_string(file).unwrap(), "keep");
    }

    #[test]
    fn oversized_messages_are_rejected_and_next_client_works() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.sock");
        let (_server, mut rx) = serve(&path).unwrap();
        let mut stream = UnixStream::connect(&path).unwrap();
        stream
            .set_write_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let _ = stream.write_all(&vec![b'x'; MAX_MESSAGE_BYTES + 1]);
        drop(stream);
        let mut stream = UnixStream::connect(&path).unwrap();
        writeln!(stream, "{}", serde_json::to_string(&message()).unwrap()).unwrap();
        assert_eq!(receive(&mut rx), message());
    }

    #[test]
    fn shutdown_interrupts_an_idle_client() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.sock");
        let (server, _rx) = serve(&path).unwrap();
        let _stream = UnixStream::connect(&path).unwrap();
        drop(server);
        assert!(!path.exists());
    }

    #[test]
    fn shutdown_interrupts_backpressure() {
        let stop = Arc::new(AtomicBool::new(false));
        let (mut tx, _rx) = mpsc::channel(1);
        while tx.try_send(message()).is_ok() {}
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.sock");
        let listener = UnixListener::bind(&path).unwrap();
        listener.set_nonblocking(true).unwrap();
        let worker_stop = stop.clone();
        let worker = thread::spawn(move || run(listener, tx, &worker_stop));
        let mut stream = UnixStream::connect(&path).unwrap();
        writeln!(stream, "{}", serde_json::to_string(&message()).unwrap()).unwrap();
        stop.store(true, Ordering::Release);
        worker.join().unwrap();
    }
}
