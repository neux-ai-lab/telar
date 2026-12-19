//! Background scans and authenticated hook application.
use super::*;
use crate::attention;

fn keep_port_agent_owner(
    owners: &mut HashMap<(u16, u32), (i64, String)>,
    key: (u16, u32),
    owner: (i64, String),
) {
    owners.entry(key).or_insert(owner);
}

/// The agent a listener belongs to: the one running in the terminal whose process
/// tree contains it. Kept once seen, so a server that outlives its parent stays
/// attributed while it listens.
fn port_agent_owner(
    terminal: Option<i64>,
    agent_in: impl Fn(i64) -> Option<String>,
) -> Option<(i64, String)> {
    let terminal = terminal?;
    Some((terminal, agent_in(terminal)?))
}

impl Telar {
    // ---------- background loops ----------

    pub(super) fn start_hook_server(
        &mut self,
        server: hooks::HookServer,
        mut rx: futures::channel::mpsc::Receiver<HookMessage>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self._hook_server = Some(server);
        self._tasks.push(cx.spawn_in(window, async move |this, cx| {
            while let Some(msg) = rx.next().await {
                if this
                    .update_in(cx, |t, window, cx| t.on_hook(msg, window, cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    pub(super) fn start_monitor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let registry = self.registry.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(SCAN_EVERY).await;
                let Ok(targets) = this.update(cx, |t, cx| t.scan_targets(cx)) else {
                    break;
                };
                let registry = registry.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move { monitor::scan(&targets, &registry) })
                    .await;
                if this
                    .update_in(cx, |t, window, cx| t.apply_scan(result, window, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        self._tasks.push(task);
    }

    /// Checks the nightly manifest shortly after launch, then every few hours.
    pub(super) fn start_update_check(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(current) = crate::update::Build::current() else {
            return;
        };
        if !crate::update::enabled() {
            return;
        }
        let url = crate::update::manifest_url();
        let task = cx.spawn_in(window, async move |this, cx| {
            let mut wait = crate::update::FIRST_CHECK_AFTER;
            loop {
                cx.background_executor().timer(wait).await;
                let url = url.clone();
                let latest = cx
                    .background_executor()
                    .spawn(async move { crate::update::fetch(&url) })
                    .await;
                wait = crate::update::next_check(latest.is_ok());
                let offered = this.update(cx, |t, cx| match latest {
                    Ok(latest) => t.offer_update(current, latest, cx),
                    // Logged, never shown: "no update known" is the safe default.
                    Err(err) => eprintln!("telar: update check failed: {err}"),
                });
                if offered.is_err() {
                    break;
                }
            }
        });
        self._tasks.push(task);
    }

    fn offer_update(
        &mut self,
        current: crate::update::Build,
        latest: crate::update::Manifest,
        cx: &mut Context<Self>,
    ) {
        let dismissed = self.store.get(crate::update::DISMISSED_KEY);
        let skipped: Vec<&str> = [dismissed.as_deref(), self.update_opened.as_deref()]
            .into_iter()
            .flatten()
            .collect();
        if crate::update::offer(current, &latest, &skipped)
            && self.update_available.as_ref() != Some(&latest)
        {
            self.update_available = Some(latest);
            cx.notify();
        }
    }

    pub(super) fn scan_targets(&mut self, cx: &mut Context<Self>) -> Vec<ScanTarget> {
        self.terms
            .iter()
            .map(|(id, e)| {
                let b = &e.view.read(cx).backend;
                ScanTarget {
                    term_id: *id,
                    shell_pid: b.shell_pid,
                    fg_pid: b.foreground_pid(),
                }
            })
            .collect()
    }

    pub(super) fn apply_scan(
        &mut self,
        result: monitor::ScanResult,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focused_term = self.focused_terminal(window, cx);
        let window_active = window.is_window_active();
        let mut transitions = vec![];
        let mut hook_candidates = Vec::new();
        for (id, scan) in result.terms {
            let Some(entry) = self.terms.get_mut(&id) else {
                continue;
            };
            let detected = self
                .registry
                .detect(&scan.fg)
                .map(|(def, p)| (def.id.clone(), p.pid));
            entry
                .tracker
                .on_detect(detected.as_ref().map(|(i, p)| (i.as_str(), *p)));
            if let Some(agent) = entry.tracker.agent_id.as_deref().and_then(|id| match id {
                "claude" => Some(install::Agent::Claude),
                "codex" => Some(install::Agent::Codex),
                "opencode" => Some(install::Agent::OpenCode),
                _ => None,
            }) && self.hooks_status.agents[install::Agent::ALL
                .iter()
                .position(|a| *a == agent)
                .unwrap_or(0)]
                != install::Status::Installed
                && !self.dismissed_hook_nudges.contains(&(id, agent))
            {
                hook_candidates.push((id, agent));
            }
            entry.fg = scan.fg.into_iter().next();
            entry.agent_cwd = scan.agent_cwd;
            entry.running_command = scan.running_command;
            if let Some(def) = entry
                .tracker
                .agent_id
                .as_deref()
                .and_then(|i| self.registry.get(i))
            {
                let view = entry.view.read(cx);
                let tail = view.backend.tail_lines(20);
                let since = view.last_output.elapsed();
                let before = entry.tracker.state;
                if entry.tracker.on_screen(def, &tail, since)
                    && entry.tracker.state.needs_attention()
                {
                    transitions.push((id, before, entry.tracker.state));
                }
            }
            if window_active && focused_term == Some(id) {
                entry.tracker.acknowledge();
            }
            self.attention
                .dedup
                .observe(id, entry.tracker.state, entry.tracker.hooks_active);
            if let Some(cwd) = scan.cwd {
                entry.cwd = cwd;
                if entry.rec.cwd != entry.cwd {
                    match self.store.update_terminal_cwd(id, &entry.cwd) {
                        Ok(()) => entry.rec.cwd = entry.cwd.clone(),
                        Err(err) => {
                            self.banner =
                                Some((true, format!("Could not save terminal directory: {err}")))
                        }
                    }
                }
            }
        }
        if self.pending_hook_nudge.is_none() {
            self.pending_hook_nudge = hook_candidates.into_iter().next();
        }
        self.home_sync();
        self.update_port_agent_owners(&result.ports);
        self.refresh_agent_usage();
        self.refresh_codex_usage(cx);
        self.publish_processes(cx);
        self.reorder.keep_live_ports(&result.ports);
        self.ports = result.ports;
        // Fallback for programs that start or stop without producing output.
        let ids: Vec<i64> = self.terms.keys().copied().collect();
        for id in ids {
            self.refresh_interactive(id, window, cx);
            // Picks up shell-integration state (cwd, exit status) between keystrokes.
            self.shell_context(id);
        }
        self.refresh_project_runtimes(cx);
        self.refresh_repos(false, cx);
        // Only while the panel shows them: no Git process for a hidden list.
        if self.files.open {
            self.refresh_changes(false, cx);
        }
        self.save_layouts();
        self.attention
            .dedup
            .retain(|id| self.terms.contains_key(&id));
        self.inbox_scan(&transitions);
        for (id, _, to) in transitions {
            if to == AgentState::Waiting {
                self.waiting_sound(id, window, cx);
            }
            self.notify_transition(id, to, window, cx);
        }
        self.check_keep_awake(cx);
        self.track_tree_moves(cx);
        self.check_agent_clash(window, cx);
        cx.notify();
    }

    fn update_port_agent_owners(&mut self, ports: &[PortInfo]) {
        let live: std::collections::HashSet<(u16, u32)> =
            ports.iter().map(|port| (port.port, port.pid)).collect();
        self.port_agent_owners.retain(|key, _| live.contains(key));

        for port in ports {
            let key = (port.port, port.pid);
            if self.port_agent_owners.contains_key(&key) {
                continue;
            }
            // Only the process tree says who started a server. A shared folder does
            // not: in a monorepo an agent at the root would otherwise claim every
            // server below it, including ones started in other terminals.
            let owner = port_agent_owner(port.owner, |id| {
                self.terms.get(&id)?.tracker.agent_id.clone()
            });
            if let Some(owner) = owner {
                keep_port_agent_owner(&mut self.port_agent_owners, key, owner);
            }
        }
    }

    pub(super) fn on_hook(
        &mut self,
        msg: HookMessage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self.terms.get_mut(&msg.term_id) else {
            return;
        };
        if !hooks::authorized(&entry.hook_token, &msg.token) {
            return;
        }
        if let Some(def) = entry
            .tracker
            .agent_id
            .as_deref()
            .and_then(|id| self.registry.get(id))
        {
            // Match the declared integration, not the registry ID: custom agent
            // definitions may reuse a built-in hook protocol.
            if def.hook.as_deref() != Some(msg.source.as_str()) {
                return;
            }
        }
        let before = entry.tracker.state;
        entry.tracker.on_hook(&msg.source, &msg.event);
        if let (Some(agent), Some(session)) = (
            entry.tracker.agent_id.as_deref(),
            msg.event["session_id"].as_str(),
        ) && self
            .store
            .save_recent_session(msg.term_id, agent, session)
            .is_ok()
        {
            entry.rec.recent_agent = Some(agent.to_owned());
            entry.rec.recent_session = Some(session.to_owned());
        }
        let after = entry.tracker.state;
        let reported = entry
            .tracker
            .agent_id
            .clone()
            .zip(msg.event["session_id"].as_str().map(str::to_owned));
        self.attention.dedup.observe(msg.term_id, after, true);
        self.observe_agent_usage(msg.term_id, &msg.source, &msg.event);
        self.observe_agent_quotas(msg.term_id, &msg.source);
        if before != after && after.needs_attention() {
            self.inbox_record(msg.term_id, after);
            if after == AgentState::Waiting {
                self.waiting_sound(msg.term_id, window, cx);
            }
            self.notify_transition(msg.term_id, after, window, cx);
        }
        if let Some((agent, session)) = reported {
            self.home_session_reported(msg.term_id, &agent, &session);
        }
        self.home_sync();
        self.check_keep_awake(cx);
        cx.notify();
    }

    /// Title and body of an agent notification, or None for states that never notify.
    fn notification_text(&self, id: i64, state: AgentState) -> Option<(String, String)> {
        let entry = self.terms.get(&id)?;
        let ws = self.workspaces.iter().find(|w| w.terminals.contains(&id));
        let agent = entry.agent_name(&self.registry).unwrap_or("Agent");
        let what = match state {
            AgentState::Waiting => "needs your input",
            AgentState::Done => "finished",
            AgentState::Error => "failed",
            _ => return None,
        };
        let title = match ws {
            Some(ws) => format!("{agent} {what} · {}", ws.rec.name),
            None => format!("{agent} {what}"),
        };
        let body = entry.tracker.detail.clone().unwrap_or_else(|| match state {
            AgentState::Waiting => "Waiting for a reply or permission.".into(),
            AgentState::Done => "Turn complete.".into(),
            _ => "The agent reported an error.".into(),
        });
        Some((title, body))
    }

    pub(super) fn notify_transition(
        &mut self,
        id: i64,
        to: AgentState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The terminal may have closed between the report and now.
        let Some(entry) = self.terms.get(&id) else {
            return;
        };
        let session = attention::session_key(
            entry.tracker.agent_id.as_deref(),
            entry.tracker.session_id(),
            entry.tracker.pid,
        );
        let workspace = self
            .workspaces
            .iter()
            .find(|w| w.terminals.contains(&id))
            .map(|w| w.rec.id);
        let level = self.attention.workspace(workspace);
        if !attention::wants(self.appearance.notifications, level, to) {
            return;
        }
        let active = window.is_window_active();
        if active && self.focused_terminal(window, cx) == Some(id) {
            return;
        }
        // The screen fallback and hooks can both report the same change.
        if !self
            .attention
            .dedup
            .admit(id, &session, to, std::time::Instant::now())
        {
            return;
        }
        let Some((title, body)) = self.notification_text(id, to) else {
            return;
        };
        if active {
            self.push_toast(id, to, title, body, cx);
            return;
        }
        let target = attention::Target {
            terminal: id,
            workspace,
        }
        .url();
        if std::env::var_os("TELAR_TEST_HIDDEN").is_some() {
            // Headless runs report instead of posting to the user's desktop.
            println!("notification {title:?} {body:?} target={target}");
            return;
        }
        if let Some(notifications) = &self.notifications
            && !notifications.send(&title, &body, &format!("telar-{id}"), Some(&target))
        {
            eprintln!("telar: notification queue saturated");
        }
        notify::request_attention(to == AgentState::Waiting);
        if notify::take_denied_notice() {
            self.banner = Some((
                true,
                "macOS notifications are off for Telar. Allow them in System Settings › Notifications › Telar.".into(),
            ));
            cx.notify();
        }
    }

    /// Delivers `telar://` URLs (notification clicks) to the window.
    pub(crate) fn start_url_listener(
        &mut self,
        mut urls: futures::channel::mpsc::UnboundedReceiver<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self._tasks.push(cx.spawn_in(window, async move |this, cx| {
            while let Some(url) = urls.next().await {
                if this
                    .update_in(cx, |t, window, cx| t.open_url(&url, window, cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    /// Handles a `telar://focus` URL; anything else is ignored. The worst a
    /// crafted URL can do is bring a terminal forward.
    pub(crate) fn open_url(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        match attention::Target::parse(url) {
            Some(target) => self.focus_notification_target(target, window, cx),
            None => eprintln!("telar: ignored unsupported URL"),
        }
    }

    /// Brings forward the terminal a notification was about, or its workspace if
    /// the terminal has closed since, or just the window.
    pub(crate) fn focus_notification_target(
        &mut self,
        target: attention::Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if std::env::var_os("TELAR_TEST_HIDDEN").is_none() {
            cx.activate(true);
            window.activate_window();
        }
        let open = self
            .workspaces
            .iter()
            .map(|w| (w.rec.id, w.terminals.as_slice()));
        match attention::resolve(target, open) {
            attention::Focus::Terminal(id) => self.show_terminal(id, window, cx),
            attention::Focus::Workspace(idx) => {
                self.activate_workspace(idx, window, cx);
                // Loading the workspace may have restored the terminal.
                if self.terms.contains_key(&target.terminal) {
                    self.show_terminal(target.terminal, window, cx);
                }
            }
            attention::Focus::Window => {}
        }
        self.toasts.retain(|t| t.terminal != target.terminal);
        cx.notify();
    }

    /// In-app notice for an agent in another terminal; it closes by itself.
    pub(super) fn push_toast(
        &mut self,
        terminal: i64,
        state: AgentState,
        title: String,
        body: String,
        cx: &mut Context<Self>,
    ) {
        self.next_toast += 1;
        let id = self.next_toast;
        self.toasts.retain(|t| t.terminal != terminal);
        self.toasts.push(Toast {
            id,
            terminal,
            state,
            title,
            body,
        });
        if self.toasts.len() > MAX_TOASTS {
            self.toasts.remove(0);
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TOAST_FOR).await;
            let _ = this.update(cx, |this, cx| {
                let before = this.toasts.len();
                this.toasts.retain(|t| t.id != id);
                if this.toasts.len() != before {
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
}

const TOAST_FOR: Duration = Duration::from_secs(6);
const MAX_TOASTS: usize = 3;

/// An agent event shown inside the window.
pub struct Toast {
    pub id: u64,
    pub terminal: i64,
    pub state: AgentState,
    pub title: String,
    pub body: String,
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    #[test]
    fn port_agent_association_does_not_change_while_listener_stays_alive() {
        let key = (5173, 42);
        let mut owners = HashMap::from([(key, (1, "opencode".to_string()))]);
        super::keep_port_agent_owner(&mut owners, key, (2, "codex".to_string()));
        assert_eq!(owners.get(&key), Some(&(1, "opencode".to_string())));
    }

    #[test]
    fn ports_belong_to_an_agent_only_through_their_terminal() {
        let agents = |id: i64| (id == 1).then(|| "claude".to_string());
        assert_eq!(
            super::port_agent_owner(Some(1), agents),
            Some((1, "claude".to_string()))
        );
        // A server in a plain terminal, or outside Telar, is never an agent's.
        assert_eq!(super::port_agent_owner(Some(2), agents), None);
        assert_eq!(super::port_agent_owner(None, agents), None);
    }
}
