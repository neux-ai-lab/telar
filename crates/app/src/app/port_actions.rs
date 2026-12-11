//! Port row actions: open, copy, stop and restart a listening server.
//!
//! A listener is Telar's when its PID descends from a Telar terminal's shell
//! (the process-tree ownership the monitor computes). Only those are signaled,
//! and only after the captured process identity and that ancestry are checked
//! again off the UI thread. Restart also needs the command line Telar itself
//! submitted from the composer, still running as the terminal's foreground job
//! (no prompt since): it interrupts that job, waits for the shell prompt and
//! submits the same line again in the same directory.
use super::*;
use telarterm_sys::{self as sys, ProcessIdentity};

const POLL: Duration = Duration::from_millis(250);
/// How long a stopped server may take to release its port.
const STOP_WAIT: Duration = Duration::from_secs(5);
/// How long an interrupted command may take to return to the shell prompt.
const INTERRUPT_WAIT: Duration = Duration::from_secs(10);
/// How long a restarted command may take to listen again.
const LISTEN_WAIT: Duration = Duration::from_secs(30);

pub(crate) fn port_url(port: u16) -> String {
    format!("http://localhost:{port}")
}

/// Who a listener belongs to, as far as Telar can verify.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ownership {
    /// The PID is in this terminal's process tree right now.
    Owned(i64),
    /// It was attributed to this terminal earlier but has left its process tree.
    Unverified(i64),
    /// Telar never saw it in a terminal.
    External,
}

/// `owner` comes from the latest process-tree scan; `attributed` from an
/// earlier one, kept while the listener stays alive.
pub(crate) fn ownership(owner: Option<i64>, attributed: Option<i64>) -> Ownership {
    match (owner, attributed) {
        (Some(id), _) => Ownership::Owned(id),
        (None, Some(id)) => Ownership::Unverified(id),
        (None, None) => Ownership::External,
    }
}

/// Why an action is unavailable for a port.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Blocked {
    External,
    Unverified,
    Busy,
    Agent,
    NotForeground,
    NoIntegration,
    NotSubmitted,
}

impl Blocked {
    pub(crate) fn reason(self) -> &'static str {
        match self {
            Blocked::External => "External process: Telar did not start it",
            Blocked::Unverified => "Ownership cannot be verified: the process left its terminal",
            Blocked::Busy => "Another port action is running in this terminal",
            Blocked::Agent => "Started by an agent: ask the agent to restart it",
            Blocked::NotForeground => "Not the terminal's foreground command",
            Blocked::NoIntegration => "Needs shell integration to see when the command exits",
            Blocked::NotSubmitted => "Telar did not send the command that started it",
        }
    }
}

/// What Telar knows about the owning terminal of a port.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct TerminalFacts {
    /// The shell reports its prompts through Telar's shell integration.
    pub integrated: bool,
    /// An agent runs in the terminal.
    pub agent: bool,
    /// The listener belongs to the foreground job the terminal's shell started.
    pub foreground: bool,
    /// That job is a command Telar submitted and no prompt has appeared since.
    pub submitted: bool,
    /// A stop or restart is already running in the terminal.
    pub busy: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PortActions {
    pub stop: Result<(), Blocked>,
    pub restart: Result<(), Blocked>,
}

/// Open and copy are always safe; stop needs verified ownership; restart also
/// needs the exact command that started the server.
pub(crate) fn port_actions(ownership: Ownership, facts: TerminalFacts) -> PortActions {
    let stop = match ownership {
        Ownership::External => Err(Blocked::External),
        Ownership::Unverified(_) => Err(Blocked::Unverified),
        Ownership::Owned(_) if facts.busy => Err(Blocked::Busy),
        Ownership::Owned(_) => Ok(()),
    };
    let command = if facts.agent {
        Err(Blocked::Agent)
    } else if !facts.foreground {
        Err(Blocked::NotForeground)
    } else if !facts.integrated {
        Err(Blocked::NoIntegration)
    } else if !facts.submitted {
        Err(Blocked::NotSubmitted)
    } else {
        Ok(())
    };
    PortActions {
        stop,
        restart: stop.and(command),
    }
}

/// Checked right before signaling: the listener is still the captured process,
/// still listens on the port and still runs inside the terminal's shell.
fn verify_owned_listener(port: &PortInfo, shell_pid: u32) -> Result<(), String> {
    if !sys::is_alive(port.identity) {
        return Err(format!("{} (PID {}) already exited", port.name, port.pid));
    }
    if !sys::listening_ports(port.pid)
        .iter()
        .any(|listener| listener.port == port.port)
    {
        return Err(format!(
            "{} (PID {}) no longer listens on :{}",
            port.name, port.pid, port.port
        ));
    }
    if !sys::descends_from(port.pid, shell_pid) {
        return Err(format!(
            "ownership cannot be verified: PID {} is no longer in its terminal",
            port.pid
        ));
    }
    Ok(())
}

/// The foreground job to interrupt for a restart, verified like the listener.
fn verify_restart_job(port: &PortInfo, shell_pid: u32) -> Result<ProcessIdentity, String> {
    verify_owned_listener(port, shell_pid)?;
    let job = port
        .job
        .ok_or_else(|| Blocked::NotForeground.reason().to_string())?;
    if !sys::is_alive(job) || !sys::descends_from(job.pid, shell_pid) {
        return Err("the command that started the server already exited".into());
    }
    if !sys::descends_from(port.pid, job.pid) {
        return Err("the server no longer belongs to its command".into());
    }
    Ok(job)
}

/// Progress of the command a restart submitted again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Relaunch {
    Listening,
    Exited(Option<i32>),
    Starting,
}

pub(crate) fn relaunch(listening: bool, running: bool, status: Option<i32>) -> Relaunch {
    if listening {
        Relaunch::Listening
    } else if !running {
        Relaunch::Exited(status)
    } else {
        Relaunch::Starting
    }
}

/// The owning terminal while a restart waits for it.
enum Job {
    Closed,
    Running,
    Idle { cwd: PathBuf, status: Option<i32> },
}

impl Telar {
    pub(crate) fn port_ownership(&self, port: &PortInfo) -> Ownership {
        let attributed = self
            .port_agent_owners
            .get(&(port.port, port.pid))
            .map(|(id, _)| *id);
        ownership(port.owner, attributed)
    }

    pub(crate) fn port_actions(&self, port: &PortInfo) -> PortActions {
        let ownership = self.port_ownership(port);
        let facts = match ownership {
            Ownership::Owned(id) => self
                .terms
                .get(&id)
                .map(|entry| TerminalFacts {
                    integrated: entry.shell.as_ref().is_some_and(|ctx| ctx.integrated),
                    agent: entry.tracker.agent_id.is_some(),
                    foreground: port.job.is_some(),
                    submitted: self.completion.running_submission(id).is_some(),
                    busy: self.port_busy.contains(&id),
                })
                .unwrap_or_default(),
            _ => TerminalFacts::default(),
        };
        port_actions(ownership, facts)
    }

    pub(crate) fn copy_port_url(&mut self, port: u16, cx: &mut Context<Self>) {
        let url = port_url(port);
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(url.clone()));
        self.banner = Some((false, format!("Copied {url}")));
        cx.notify();
    }

    /// One scan outside the regular interval, so the panel shows an action's result.
    pub(crate) fn rescan_ports(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let targets = self.scan_targets(cx);
        let registry = self.registry.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { monitor::scan(&targets, &registry) })
                .await;
            let _ = this.update_in(cx, |t, window, cx| t.apply_scan(result, window, cx));
        })
        .detach();
    }

    fn port_blocked(&mut self, verb: &str, port: u16, blocked: Blocked, cx: &mut Context<Self>) {
        self.banner = Some((true, format!("Cannot {verb} :{port}: {}", blocked.reason())));
        cx.notify();
    }

    /// Owner terminal, its shell PID and its name, for an owned port.
    fn port_terminal(&self, port: &PortInfo, cx: &gpui::App) -> Option<(i64, u32, String)> {
        let id = port.owner?;
        let entry = self.terms.get(&id)?;
        let shell_pid = entry.view.read(cx).backend.shell_pid;
        Some((id, shell_pid, self.display_name(id, cx)))
    }

    /// SIGTERM to a listener Telar owns, after confirmation.
    pub fn stop_port(&mut self, port: PortInfo, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(blocked) = self.port_actions(&port).stop {
            return self.port_blocked("stop", port.port, blocked, cx);
        }
        let Some((term, shell_pid, terminal)) = self.port_terminal(&port, cx) else {
            return self.port_blocked("stop", port.port, Blocked::Unverified, cx);
        };
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("Stop :{} ({})?", port.port, port.name),
            Some(&format!(
                "Sends SIGTERM to {} (PID {}) in terminal “{terminal}”.",
                port.name, port.pid
            )),
            &["Stop", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let claimed = this.update(cx, |t, cx| {
                let actions = t.port_actions(&port);
                match actions.stop {
                    Ok(()) => t.port_busy.insert(term),
                    Err(blocked) => {
                        t.port_blocked("stop", port.port, blocked, cx);
                        false
                    }
                }
            });
            if !matches!(claimed, Ok(true)) {
                return;
            }
            let target = port.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    verify_owned_listener(&target, shell_pid)?;
                    sys::terminate_listener(target.identity, target.port)
                        .map_err(|err| err.to_string())
                })
                .await;
            let message = match result {
                Err(err) => (true, format!("Could not stop :{}: {err}", port.port)),
                Ok(()) => {
                    let mut waited = Duration::ZERO;
                    let mut stopped = false;
                    while waited < STOP_WAIT {
                        cx.background_executor().timer(POLL).await;
                        waited += POLL;
                        let probe = port.clone();
                        stopped = cx
                            .background_executor()
                            .spawn(async move { !still_listening(&probe) })
                            .await;
                        if stopped {
                            break;
                        }
                    }
                    if stopped {
                        (
                            false,
                            format!("Stopped :{}: {} exited", port.port, port.name),
                        )
                    } else {
                        (
                            true,
                            format!(
                                "{} (PID {}) still listens on :{} {} seconds after SIGTERM",
                                port.name,
                                port.pid,
                                port.port,
                                STOP_WAIT.as_secs()
                            ),
                        )
                    }
                }
            };
            let _ = this.update_in(cx, |t, window, cx| {
                t.port_busy.remove(&term);
                t.banner = Some(message);
                t.rescan_ports(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Interrupts the command that started an owned server and submits it again
    /// in the same terminal, after confirmation.
    pub fn restart_port(&mut self, port: PortInfo, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(blocked) = self.port_actions(&port).restart {
            return self.port_blocked("restart", port.port, blocked, cx);
        }
        let Some((term, shell_pid, terminal)) = self.port_terminal(&port, cx) else {
            return self.port_blocked("restart", port.port, Blocked::Unverified, cx);
        };
        let Some(submission) = self.completion.running_submission(term).cloned() else {
            return self.port_blocked("restart", port.port, Blocked::NotSubmitted, cx);
        };
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("Restart :{} ({})?", port.port, port.name),
            Some(&format!(
                "Interrupts “{}” in terminal “{terminal}” like Ctrl-C, waits for the shell prompt, then runs the same command again in {}.",
                submission.command,
                submission.cwd.display()
            )),
            &["Restart", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            // Nothing may have changed while the dialog was open.
            let claimed = this.update(cx, |t, cx| {
                let same = t.completion.running_submission(term) == Some(&submission);
                let fg = t
                    .terms
                    .get(&term)
                    .and_then(|e| e.view.read(cx).backend.foreground_pid());
                match t.port_actions(&port).restart {
                    Err(blocked) => {
                        t.port_blocked("restart", port.port, blocked, cx);
                        false
                    }
                    Ok(()) if !same || fg != port.job.map(|job| job.pid) => {
                        t.banner = Some((
                            true,
                            format!(
                                "Cannot restart :{}: the terminal ran another command since",
                                port.port
                            ),
                        ));
                        cx.notify();
                        false
                    }
                    Ok(()) => t.port_busy.insert(term),
                }
            });
            if !matches!(claimed, Ok(true)) {
                return;
            }
            let result = restart(&this, cx, &port, term, shell_pid, &submission).await;
            let _ = this.update_in(cx, |t, window, cx| {
                t.port_busy.remove(&term);
                t.banner = Some(match result {
                    Ok(message) => (false, message),
                    Err(message) => (true, message),
                });
                t.rescan_ports(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn job_state(&mut self, term: i64, row: i64, cx: &mut Context<Self>) -> Job {
        if !self.terms.contains_key(&term) {
            return Job::Closed;
        }
        let ctx = self.shell_context(term);
        let Some(entry) = self.terms.get(&term) else {
            return Job::Closed;
        };
        let view = entry.view.read(cx);
        if view.exited {
            return Job::Closed;
        }
        let pending = self
            .completion
            .running_submission(term)
            .is_some_and(|submission| submission.row == row);
        if pending || view.program_running() {
            Job::Running
        } else {
            Job::Idle {
                cwd: ctx.cwd.clone(),
                status: ctx.last_status,
            }
        }
    }
}

fn still_listening(port: &PortInfo) -> bool {
    sys::is_alive(port.identity)
        && sys::listening_ports(port.pid)
            .iter()
            .any(|listener| listener.port == port.port)
}

/// Runs a confirmed restart; `Ok` and `Err` carry the message to show.
async fn restart(
    this: &gpui::WeakEntity<Telar>,
    cx: &mut gpui::AsyncWindowContext,
    port: &PortInfo,
    term: i64,
    shell_pid: u32,
    submission: &completion::Submission,
) -> Result<String, String> {
    let command = submission.command.clone();
    let closed = || format!("Restart stopped: the terminal running “{command}” closed");
    let target = port.clone();
    cx.background_executor()
        .spawn(async move {
            let job = verify_restart_job(&target, shell_pid)?;
            sys::interrupt_job(job).map_err(|err| err.to_string())
        })
        .await
        .map_err(|err| format!("Could not restart :{}: {err}", port.port))?;

    // Wait for the shell prompt: only then is the terminal ready for the line.
    let mut waited = Duration::ZERO;
    let cwd = loop {
        cx.background_executor().timer(POLL).await;
        waited += POLL;
        match this
            .update(cx, |t, cx| t.job_state(term, submission.row, cx))
            .map_err(|_| closed())?
        {
            Job::Closed => return Err(closed()),
            Job::Idle { cwd, .. } => break cwd,
            Job::Running if waited >= INTERRUPT_WAIT => {
                return Err(format!(
                    "Restart failed: “{command}” was still running {} seconds after Ctrl-C; nothing was run again",
                    INTERRUPT_WAIT.as_secs()
                ));
            }
            Job::Running => {}
        }
    };
    if cwd != submission.cwd {
        return Err(format!(
            "Stopped :{}, but the terminal is now in {} instead of {}; “{command}” was not run again",
            port.port,
            cwd.display(),
            submission.cwd.display()
        ));
    }

    let row = this
        .update(cx, |t, cx| {
            // Raw input types at the prompt directly: the line could join a draft.
            let sent = t.terms.get(&term).is_some_and(|e| {
                !e.raw_input && e.view.read(cx).write_str(&format!("{command}\r"))
            });
            if sent {
                t.record_submitted(term, &command);
            }
            sent.then(|| t.completion.running_submission(term).map(|s| s.row))
        })
        .map_err(|_| closed())?
        .ok_or_else(|| {
            format!(
                "Stopped :{}, but could not send “{command}” to the terminal",
                port.port
            )
        })?;

    // Report whether the command listens again or exits first.
    let mut waited = Duration::ZERO;
    while waited < LISTEN_WAIT {
        cx.background_executor().timer(POLL).await;
        waited += POLL;
        let state = this
            .update(cx, |t, cx| {
                let listening = t
                    .ports
                    .iter()
                    .any(|p| p.port == port.port && p.owner == Some(term));
                // Without a history row only the port tells.
                let job = row.map(|row| t.job_state(term, row, cx));
                match job {
                    Some(Job::Closed) => None,
                    Some(Job::Idle { status, .. }) => Some(relaunch(listening, false, status)),
                    Some(Job::Running) | None => Some(relaunch(listening, true, None)),
                }
            })
            .ok()
            .flatten()
            .ok_or_else(closed)?;
        match state {
            Relaunch::Listening => return Ok(format!("Restarted :{} with “{command}”", port.port)),
            Relaunch::Exited(Some(status)) => {
                return Err(format!(
                    "Restart failed: “{command}” exited with status {status}"
                ));
            }
            Relaunch::Exited(None) => {
                return Err(format!("Restart failed: “{command}” exited"));
            }
            Relaunch::Starting => {}
        }
    }
    Err(format!(
        "“{command}” is running again, but nothing listens on :{} after {} seconds",
        port.port,
        LISTEN_WAIT.as_secs()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> TerminalFacts {
        TerminalFacts {
            integrated: true,
            agent: false,
            foreground: true,
            submitted: true,
            busy: false,
        }
    }

    #[test]
    fn ownership_comes_only_from_the_current_process_tree() {
        assert_eq!(ownership(Some(3), None), Ownership::Owned(3));
        assert_eq!(ownership(Some(3), Some(4)), Ownership::Owned(3));
        // Attributed by an earlier scan, but no longer under the terminal.
        assert_eq!(ownership(None, Some(4)), Ownership::Unverified(4));
        assert_eq!(ownership(None, None), Ownership::External);
    }

    #[test]
    fn external_and_unverified_listeners_cannot_be_stopped_or_restarted() {
        for (owner, blocked) in [
            (Ownership::External, Blocked::External),
            (Ownership::Unverified(1), Blocked::Unverified),
        ] {
            let actions = port_actions(owner, facts());
            assert_eq!(actions.stop, Err(blocked));
            assert_eq!(actions.restart, Err(blocked));
        }
    }

    #[test]
    fn owned_listeners_restart_only_with_a_verified_command() {
        let owned = Ownership::Owned(1);
        assert_eq!(
            port_actions(owned, facts()),
            PortActions {
                stop: Ok(()),
                restart: Ok(())
            }
        );
        for (changed, blocked) in [
            (
                TerminalFacts {
                    agent: true,
                    ..facts()
                },
                Blocked::Agent,
            ),
            (
                TerminalFacts {
                    foreground: false,
                    ..facts()
                },
                Blocked::NotForeground,
            ),
            (
                TerminalFacts {
                    integrated: false,
                    ..facts()
                },
                Blocked::NoIntegration,
            ),
            (
                TerminalFacts {
                    submitted: false,
                    ..facts()
                },
                Blocked::NotSubmitted,
            ),
        ] {
            let actions = port_actions(owned, changed);
            // Stopping stays available: it needs only verified ownership.
            assert_eq!(actions.stop, Ok(()));
            assert_eq!(actions.restart, Err(blocked));
        }
        let busy = port_actions(
            owned,
            TerminalFacts {
                busy: true,
                ..facts()
            },
        );
        assert_eq!(busy.stop, Err(Blocked::Busy));
        assert_eq!(busy.restart, Err(Blocked::Busy));
    }

    #[test]
    fn a_restart_reports_listening_before_exit() {
        assert_eq!(relaunch(true, false, Some(1)), Relaunch::Listening);
        assert_eq!(relaunch(false, false, Some(1)), Relaunch::Exited(Some(1)));
        assert_eq!(relaunch(false, true, None), Relaunch::Starting);
    }

    #[test]
    fn urls_point_at_localhost() {
        assert_eq!(port_url(5173), "http://localhost:5173");
    }

    fn own_listener() -> (std::net::TcpListener, PortInfo) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let pid = std::process::id();
        let port = PortInfo {
            port: listener.local_addr().unwrap().port(),
            pid,
            identity: sys::identity(pid).unwrap(),
            name: "test".into(),
            cmd: "test".into(),
            owner: Some(1),
            cwd: None,
            job: None,
        };
        (listener, port)
    }

    #[test]
    fn a_listener_outside_the_terminal_is_never_signaled() {
        let (_listener, port) = own_listener();
        // The test process stands in for a server inside the terminal's shell.
        assert_eq!(verify_owned_listener(&port, port.pid), Ok(()));
        let mut unrelated = std::process::Command::new("/bin/sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let err = verify_owned_listener(&port, unrelated.id()).unwrap_err();
        assert!(err.contains("ownership cannot be verified"), "{err}");
        unrelated.kill().unwrap();
        unrelated.wait().unwrap();
    }

    #[test]
    fn stale_pids_and_closed_ports_are_rejected() {
        let (listener, port) = own_listener();
        let mut child = std::process::Command::new("/bin/sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let stale = PortInfo {
            pid: child.id(),
            identity: sys::identity(child.id()).unwrap(),
            ..port.clone()
        };
        child.kill().unwrap();
        child.wait().unwrap();
        let err = verify_owned_listener(&stale, port.pid).unwrap_err();
        assert!(err.contains("already exited"), "{err}");

        drop(listener);
        let err = verify_owned_listener(&port, port.pid).unwrap_err();
        assert!(err.contains("no longer listens"), "{err}");
        assert!(!still_listening(&port));
    }

    #[test]
    fn restart_needs_the_listener_inside_a_live_foreground_job() {
        let (_listener, port) = own_listener();
        let err = verify_restart_job(&port, port.pid).unwrap_err();
        assert_eq!(err, Blocked::NotForeground.reason());
        // A job the listener does not belong to.
        let mut other = std::process::Command::new("/bin/sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let job = sys::identity(other.id()).unwrap();
        let foreign = PortInfo {
            job: Some(job),
            ..port.clone()
        };
        let err = verify_restart_job(&foreign, port.pid).unwrap_err();
        assert!(err.contains("no longer belongs"), "{err}");
        other.kill().unwrap();
        other.wait().unwrap();
        let err = verify_restart_job(&foreign, port.pid).unwrap_err();
        assert!(err.contains("already exited"), "{err}");
        // The listener's own process as its job leader.
        let own = PortInfo {
            job: Some(port.identity),
            ..port
        };
        assert_eq!(verify_restart_job(&own, own.pid), Ok(own.identity));
    }
}
