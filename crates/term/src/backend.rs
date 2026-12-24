//! PTY + terminal emulation (alacritty_terminal). No UI here.

use std::collections::HashMap;
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::path::PathBuf;
use std::sync::Arc;

pub use crate::events::{EventReceiver, Listener};
use alacritty_terminal::event::WindowSize;
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::tty;
use anyhow::{Context as _, Result};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GridSize {
    pub cols: usize,
    pub rows: usize,
}

impl Dimensions for GridSize {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

/// Locale given to terminals when Telar itself was started without one.
const FALLBACK_LANG: &str = "en_US.UTF-8";

/// Whether any variable that decides the character encoding is set. An empty
/// one counts as missing, as it does for `setlocale`.
fn has_locale(var: impl Fn(&str) -> Option<String>) -> bool {
    ["LC_ALL", "LC_CTYPE", "LANG"]
        .iter()
        .any(|name| var(name).is_some_and(|value| !value.is_empty()))
}

pub struct SpawnOptions {
    pub cwd: PathBuf,
    pub env: HashMap<String, String>,
    /// `None` = the user's login shell.
    pub program: Option<(String, Vec<String>)>,
    pub cursor: alacritty_terminal::vte::ansi::CursorStyle,
}

pub struct Backend {
    pub term: Arc<FairMutex<Term<Listener>>>,
    sender: EventLoopSender,
    /// pid of the shell started in the PTY.
    pub shell_pid: u32,
    /// `shell_pid` is `/usr/bin/login`, which may run the shell as its child.
    via_login: bool,
    /// Duplicate of the PTY master, used to query the foreground process group.
    pty_fd: OwnedFd,
    size: std::sync::Mutex<GridSize>,
}

impl Backend {
    pub fn spawn(opts: SpawnOptions) -> Result<(Self, EventReceiver)> {
        let (listener, rx) = crate::events::channel();

        let mut env = opts.env;
        env.entry("TERM".into())
            .or_insert_with(|| "xterm-256color".into());
        env.entry("COLORTERM".into())
            .or_insert_with(|| "truecolor".into());
        env.insert("TERM_PROGRAM".into(), "Telar".into());
        // Telar opens OSC 8 links, but `TERM_PROGRAM=Telar` is unknown to the usual
        // detection, so Node CLIs (Claude Code among them) would print bare URLs that
        // their own wrapping cuts across rows.
        env.entry("FORCE_HYPERLINK".into())
            .or_insert_with(|| "1".into());
        // An app opened from Finder or the Dock inherits no locale. Programs then
        // assume a legacy encoding: `pbcopy` alone turns "ñ" into "√±".
        if !has_locale(|name| env.get(name).cloned().or_else(|| std::env::var(name).ok())) {
            env.insert("LANG".into(), FALLBACK_LANG.into());
        }

        // alacritty's default macOS spawn (no program) also goes through login.
        let via_login = opts
            .program
            .as_ref()
            .map_or(cfg!(target_os = "macos"), |(p, _)| p == "/usr/bin/login");
        let pty_opts = tty::Options {
            shell: opts.program.map(|(p, a)| tty::Shell::new(p, a)),
            working_directory: Some(opts.cwd),
            drain_on_exit: true,
            env,
        };
        let size = GridSize { cols: 80, rows: 24 };
        let window_size = WindowSize {
            num_lines: 24,
            num_cols: 80,
            cell_width: 8,
            cell_height: 16,
        };
        let pty = tty::new(&pty_opts, window_size, 0).context("could not create PTY")?;
        let shell_pid = pty.child().id();
        // The owned duplicate is close-on-exec: later shells must not inherit
        // another terminal's master and keep that terminal alive after close.
        let pty_fd = pty
            .file()
            .as_fd()
            .try_clone_to_owned()
            .context("could not duplicate PTY")?;

        let config = Config {
            default_cursor_style: opts.cursor,
            ..Config::default()
        };
        let term = Arc::new(FairMutex::new(Term::new(config, &size, listener.clone())));
        let event_loop = EventLoop::new(term.clone(), listener, pty, true, false)?;
        let sender = event_loop.channel();
        event_loop.spawn();

        Ok((
            Self {
                term,
                sender,
                shell_pid,
                via_login,
                pty_fd,
                size: std::sync::Mutex::new(size),
            },
            rx,
        ))
    }

    pub fn write(&self, bytes: impl Into<std::borrow::Cow<'static, [u8]>>) {
        let _ = self.try_write(bytes);
    }

    /// Whether input was accepted by the PTY event loop (not a delivery ACK).
    pub fn try_write(&self, bytes: impl Into<std::borrow::Cow<'static, [u8]>>) -> bool {
        let bytes = bytes.into();
        bytes.is_empty() || self.sender.send(Msg::Input(bytes)).is_ok()
    }

    pub fn size(&self) -> GridSize {
        *self.size.lock().unwrap()
    }

    pub fn resize(&self, size: GridSize, cell_width: f32, cell_height: f32) {
        {
            let mut cur = self.size.lock().unwrap();
            if size == *cur || size.cols < 2 || size.rows < 1 {
                return;
            }
            *cur = size;
        }
        self.term.lock().resize(size);
        let _ = self.sender.send(Msg::Resize(WindowSize {
            num_lines: size.rows as u16,
            num_cols: size.cols as u16,
            cell_width: cell_width as u16,
            cell_height: cell_height as u16,
        }));
    }

    /// Process group leader running in the foreground of the PTY (e.g. `claude`, `vim`).
    pub fn foreground_pid(&self) -> Option<u32> {
        // SAFETY: pty_fd is an owned, live duplicate of this PTY master.
        let pgrp = unsafe { libc::tcgetpgrp(self.pty_fd.as_raw_fd()) };
        (pgrp > 0).then_some(pgrp as u32)
    }

    /// A program other than the shell owns the PTY foreground.
    ///
    /// The default spawn runs the shell through `/usr/bin/login`, which on some macOS
    /// versions forks the shell instead of exec'ing it: the idle shell is then login's
    /// child and leads its own group (same rule as the process monitor).
    pub fn foreground_is_program(&self) -> bool {
        self.foreground_pid()
            .is_some_and(|pid| pid != self.shell_pid && !self.is_login_shell(pid))
    }

    fn is_login_shell(&self, pid: u32) -> bool {
        // login runs as root: its name is unreadable, so trust how it was spawned.
        self.via_login && telarterm_sys::ppid(pid) == Some(self.shell_pid)
    }

    /// Stops what runs in this terminal: SIGTERM to the foreground job, then
    /// SIGHUP to the shell, which forwards it to its remaining jobs.
    pub fn terminate(&self) {
        let shell = self.shell_pid as libc::pid_t;
        // SAFETY: plain signal syscalls on pids/process groups this PTY owns.
        unsafe {
            if let Some(pgrp) = self.foreground_pid().map(|p| p as libc::pid_t)
                && pgrp != shell
            {
                libc::killpg(pgrp, libc::SIGTERM);
                libc::killpg(pgrp, libc::SIGHUP);
            }
            libc::kill(shell, libc::SIGHUP);
        }
    }

    /// Last `n` non-empty lines of visible screen + scrollback, for heuristics and summaries.
    /// Block headers in the last `history` scrollback lines and on screen.
    pub fn block_headers(&self, history: usize) -> Vec<crate::blocks::Header> {
        let term = self.term.lock();
        let bottom = Line(term.grid().screen_lines() as i32 - 1);
        crate::blocks::layout(&*term, Line(-(history as i32)), bottom)
            .into_iter()
            .filter_map(|row| match row {
                crate::blocks::Row::Header(header) => Some(header),
                _ => None,
            })
            .collect()
    }

    pub fn tail_lines(&self, n: usize) -> Vec<String> {
        let term = self.term.lock();
        let grid = term.grid();
        let cols = grid.columns();
        let mut out = Vec::new();
        let bottom = grid.screen_lines() as i32 - 1;
        let top = -(grid.history_size() as i32);
        let mut line = bottom;
        while line >= top && out.len() < n {
            let row = &grid[Line(line)];
            let text: String = (0..cols).map(|c| row[Column(c)].c).collect();
            let text = text.trim_end().to_string();
            if !text.is_empty() || !out.is_empty() {
                out.push(text);
            }
            line -= 1;
        }
        out.reverse();
        while out.last().is_some_and(|l| l.is_empty()) {
            out.pop();
        }
        out
    }

    pub fn cursor_point(&self) -> Point {
        self.term.lock().grid().cursor.point
    }
}

impl Drop for Backend {
    fn drop(&mut self) {
        let _ = self.sender.send(Msg::Shutdown);
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn wait_until(what: &str, mut ready: impl FnMut() -> bool) {
        let start = Instant::now();
        while !ready() {
            assert!(
                start.elapsed() < Duration::from_secs(15),
                "timed out: {what}"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn only_a_missing_or_empty_locale_needs_the_fallback() {
        let with = |name: &'static str, value: &'static str| {
            has_locale(move |asked| (asked == name).then(|| value.to_string()))
        };
        assert!(!has_locale(|_| None));
        assert!(!with("LANG", ""));
        assert!(with("LANG", "es_ES.UTF-8"));
        assert!(with("LC_CTYPE", "UTF-8"));
        assert!(with("LC_ALL", "C"), "an explicit choice is respected");
    }

    /// The default spawn goes through `/usr/bin/login`, which may fork the shell
    /// instead of exec'ing it: the idle shell then leads the foreground group.
    #[test]
    fn idle_login_shell_is_not_a_program() {
        let dir = tempfile::tempdir().unwrap();
        let (backend, _rx) = Backend::spawn(SpawnOptions {
            cwd: dir.path().to_path_buf(),
            env: HashMap::new(),
            program: None,
            cursor: Default::default(),
        })
        .unwrap();
        // Wait for the interactive shell to own the terminal: login's pid when it
        // execs the shell, or login's child when it forks it. login itself (its
        // name is unreadable) and startup jobs are not shells, so they never match.
        // Before the fix the forked shell never counted as idle and this timed out.
        let is_shell = |pid: u32| {
            telarterm_sys::name(pid).is_some_and(|n| {
                matches!(n.trim_start_matches('-'), "zsh" | "bash" | "fish" | "sh")
            })
        };
        wait_until("idle login shell not counted as a program", || {
            backend.foreground_pid().is_some_and(|pid| {
                (pid == backend.shell_pid || telarterm_sys::ppid(pid) == Some(backend.shell_pid))
                    && is_shell(pid)
            }) && !backend.foreground_is_program()
        });

        // A real foreground job still counts.
        backend.write(b"sleep 30\r".as_slice());
        wait_until("sleep in foreground", || {
            backend
                .foreground_pid()
                .and_then(telarterm_sys::name)
                .is_some_and(|n| n == "sleep")
        });
        assert!(backend.foreground_is_program());
        backend.terminate();
    }
}
