//! Background scans and authenticated hook application.
use super::*;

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
        self.refresh_agent_usage();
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
        self.save_layouts();
        for (id, _, to) in transitions {
            self.notify_transition(id, to, window, cx);
        }
        cx.notify();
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
        let after = entry.tracker.state;
        self.observe_agent_usage(msg.term_id, &msg.source, &msg.event);
        self.observe_agent_quotas(msg.term_id, &msg.source);
        if before != after && after.needs_attention() {
            self.notify_transition(msg.term_id, after, window, cx);
        }
        cx.notify();
    }

    pub(super) fn pending_notify(&mut self, id: i64, state: AgentState) {
        let Some(entry) = self.terms.get(&id) else {
            return;
        };
        let ws = self.workspaces.iter().find(|w| w.terminals.contains(&id));
        let ws_name = ws.map(|w| w.rec.name.clone()).unwrap_or_default();
        let agent = entry
            .agent_name(&self.registry)
            .unwrap_or("Agent")
            .to_string();
        let what = match state {
            AgentState::Waiting => entry
                .tracker
                .detail
                .clone()
                .unwrap_or_else(|| "needs your input".into()),
            AgentState::Done => "finished".into(),
            AgentState::Error => "failed".into(),
            _ => return,
        };
        if let Some(notifications) = &self.notifications
            && !notifications.send(&format!("Telar · {ws_name}"), &format!("{agent} — {what}"))
        {
            eprintln!("telar: notification queue saturated");
        }
    }

    pub(super) fn notify_transition(
        &mut self,
        id: i64,
        to: AgentState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let visible_and_focused =
            window.is_window_active() && self.focused_terminal(window, cx) == Some(id);
        if !visible_and_focused {
            self.pending_notify(id, to);
        }
    }
}
