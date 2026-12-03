//! Deadline- and cancellation-aware subprocess boundary. Bounded pipe reads
//! avoid deadlocks on full stdout/stderr without spawning unowned reader threads.
use std::io::{self, Read};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Output, Stdio};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default)]
pub struct Cancellation(Arc<AtomicBool>);
impl Cancellation {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

const OUTPUT_LIMIT: usize = 1024 * 1024;

struct Process(Child, bool);
impl Drop for Process {
    fn drop(&mut self) {
        if self.1 {
            return;
        }
        // SAFETY: process_group(0) made the child's PID its own process group;
        // the child has not been reaped on error paths, so its ID cannot be reused.
        unsafe {
            libc::kill(-(self.0.id() as i32), libc::SIGKILL);
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn nonblocking(fd: RawFd) -> io::Result<()> {
    // SAFETY: fd is borrowed from the live child pipe and not closed here.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn drain(pipe: &mut impl Read, bytes: &mut Vec<u8>) -> io::Result<()> {
    let mut chunk = [0; 8192];
    // Bound work per poll even if a hostile child continuously refills the pipe.
    for _ in 0..8 {
        match pipe.read(&mut chunk) {
            Ok(0) => return Ok(()),
            Ok(n) => {
                if bytes.len() + n > OUTPUT_LIMIT {
                    return Err(io::Error::other("subprocess output limit exceeded"));
                }
                bytes.extend_from_slice(&chunk[..n]);
            }
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => return Ok(()),
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
    }
    Ok(())
}

pub fn run(command: &mut Command, timeout: Duration, cancel: &Cancellation) -> io::Result<Output> {
    if cancel.is_cancelled() {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "operation cancelled",
        ));
    }
    let mut process = Process(
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()?,
        false,
    );
    let mut stdout = process.0.stdout.take().expect("piped stdout");
    let mut stderr = process.0.stderr.take().expect("piped stderr");
    nonblocking(stdout.as_raw_fd())?;
    nonblocking(stderr.as_raw_fd())?;
    let deadline = Instant::now() + timeout;
    let (mut out, mut err) = (Vec::new(), Vec::new());
    loop {
        if cancel.is_cancelled() {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "operation cancelled",
            ));
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "subprocess deadline exceeded",
            ));
        }
        drain(&mut stdout, &mut out)?;
        drain(&mut stderr, &mut err)?;
        if let Some(status) = process.0.try_wait()? {
            process.1 = true;
            // At most OUTPUT_LIMIT bytes remain in each kernel pipe. Drain the
            // tail without waiting for EOF (a detached descendant may hold it).
            for _ in 0..OUTPUT_LIMIT / 65536 {
                drain(&mut stdout, &mut out)?;
                drain(&mut stderr, &mut err)?;
            }
            return Ok(Output {
                status,
                stdout: out,
                stderr: err,
            });
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn captures_both_pipes_and_exit_status() {
        let output = run(
            Command::new("/bin/sh").args(["-c", "printf out; printf err >&2; exit 7"]),
            Duration::from_secs(2),
            &Cancellation::default(),
        )
        .unwrap();
        assert_eq!(output.stdout, b"out");
        assert_eq!(output.stderr, b"err");
        assert_eq!(output.status.code(), Some(7));
    }
    #[test]
    fn deadline_and_cancellation_interrupt_children() {
        let error = run(
            Command::new("/bin/sh").args(["-c", "sleep 10 & wait"]),
            Duration::from_millis(50),
            &Cancellation::default(),
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        let cancellation = Cancellation::default();
        let trigger = cancellation.clone();
        let worker = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            trigger.cancel();
        });
        let error = run(
            Command::new("/bin/sleep").arg("10"),
            Duration::from_secs(2),
            &cancellation,
        )
        .unwrap_err();
        worker.join().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::Interrupted);
    }
    #[test]
    fn output_flood_is_bounded() {
        assert!(
            run(
                &mut Command::new("/usr/bin/yes"),
                Duration::from_secs(3),
                &Cancellation::default()
            )
            .unwrap_err()
            .to_string()
            .contains("output limit")
        );
    }
}
