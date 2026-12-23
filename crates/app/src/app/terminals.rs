//! Terminal lifecycle, focus and command target coordination.
use super::*;

impl Telar {
    /// Explicitly resume a known session in its owning terminal; never runs during restore.
    pub fn resume_recent_session(&mut self, id: i64, cx: &mut Context<Self>) {
        let Some(entry) = self.terms.get(&id) else {
            return;
        };
        let (Some(agent_id), Some(session)) = (&entry.rec.recent_agent, &entry.rec.recent_session)
        else {
            return;
        };
        let command = self
            .registry
            .get(agent_id)
            .and_then(|agent| agent.resume_command(session));
        let Some(command) = command else {
            return;
        };
        let command = format!("{command}\r");
        let ok = entry.view.update(cx, |view, _| view.write_str(&command));
        if !ok {
            self.banner = Some((
                true,
                "Could not send the resume command; session details were kept.".into(),
            ));
        }
        cx.notify();
    }

    // ---------- terminals ----------

    pub fn spawn_terminal(
        &mut self,
        ws_idx: usize,
        home: PathBuf,
        rec: Option<TerminalRecord>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<i64> {
        let ws = self.workspaces.get(ws_idx)?;
        let is_new = rec.is_none();
        let rec = match rec {
            Some(r) => r,
            None => match self.store.add_terminal(ws.rec.id, &home, None) {
                Ok(r) => r,
                Err(e) => {
                    self.banner = Some((true, format!("Could not create terminal: {e}")));
                    return None;
                }
            },
        };
        let cwd = if rec.cwd.is_dir() {
            rec.cwd.clone()
        } else if home.is_dir() {
            home.clone()
        } else {
            dirs::home_dir().unwrap_or_default()
        };
        let mut env = HashMap::new();
        env.insert(hooks::ENV_TERM_ID.to_string(), rec.id.to_string());
        env.insert(hooks::ENV_SOCK.to_string(), self.sock.display().to_string());
        env.insert("TELAR_WORKSPACE".into(), ws.rec.name.clone());
        let hook_token = match hooks::new_token() {
            Ok(token) => token,
            Err(err) => {
                if is_new {
                    let _ = self.store.remove_terminal(rec.id);
                }
                self.banner = Some((true, format!("Could not create terminal capability: {err}")));
                return None;
            }
        };
        env.insert(hooks::ENV_TOKEN.into(), hook_token.clone());
        let mut program = self.config.command.clone();
        let mut expect_integration = false;
        // The login shell or a configured shell command (zsh/bash/fish) gets the hook;
        // any other configured program runs untouched.
        if let Some(integration) = &self.integration {
            let shell = std::env::var("SHELL").unwrap_or_default();
            match integration.launch(&shell, self.config.command.as_ref(), rec.id) {
                Ok(Some(launch)) => {
                    expect_integration = true;
                    env.extend(launch.env);
                    program = launch.program;
                }
                Ok(None) => {}
                Err(err) => eprintln!("telar: shell integration skipped: {err}"),
            }
        }
        let opts = SpawnOptions {
            cwd: cwd.clone(),
            env,
            program,
            cursor: telarterm_term::cursor_style(&self.config),
        };
        let (backend, rx) = match Backend::spawn(opts) {
            Ok(x) => x,
            Err(e) => {
                if is_new && let Err(err) = self.store.remove_terminal(rec.id) {
                    eprintln!("telar: could not roll back failed terminal: {err}");
                }
                self.banner = Some((true, format!("Could not start shell: {e}")));
                return None;
            }
        };
        let style = self.style.clone();
        // Shells start idle at their prompt: typing goes through the composer.
        let view = cx.new(|cx| {
            let mut view = TerminalView::from_backend(backend, rx, style, cx);
            view.set_input_locked(true, cx);
            view
        });
        let id = rec.id;
        let sub = cx.subscribe_in(
            &view,
            window,
            move |this, _view, ev: &TerminalEvent, window, cx| match ev {
                TerminalEvent::Exited => this.close_terminal(id, window, cx),
                TerminalEvent::TitleChanged | TerminalEvent::Bell => cx.notify(),
                TerminalEvent::Activity => this.refresh_interactive(id, window, cx),
                TerminalEvent::PasteRequest => {
                    // A program reading the keyboard gets the paste; otherwise it
                    // goes to the composer, like typed keys.
                    let target = if this.takes_raw_keys(id) {
                        crate::app::attachments::PasteTarget::Terminal(id)
                    } else {
                        if this.active_ws().and_then(|ws| ws.active_terminal()) != Some(id) {
                            this.show_terminal(id, window, cx);
                        }
                        crate::app::attachments::PasteTarget::Composer
                    };
                    this.paste_into(target, window, cx);
                }
                TerminalEvent::InputRedirect(text) => {
                    let text = text.clone();
                    if this.active_ws().and_then(|ws| ws.active_terminal()) != Some(id) {
                        this.show_terminal(id, window, cx);
                    }
                    this.command_input.update(cx, |input, cx| {
                        if let Some(text) = &text {
                            input.insert(text, cx);
                        }
                    });
                    let focus = gpui::Focusable::focus_handle(this.command_input.read(cx), cx);
                    window.focus(&focus);
                    cx.notify();
                }
                TerminalEvent::Overloaded(count) => {
                    this.banner = Some((
                        true,
                        format!("Terminal event overload: {count} protocol events rejected"),
                    ));
                    cx.notify();
                }
            },
        );
        let project_runtimes = project_runtimes::ProjectRuntimes::load(
            &self.store,
            rec.workspace_id,
            &cwd,
            expect_integration,
        );
        self.terms.insert(
            id,
            TermEntry {
                rec,
                view,
                tracker: AgentTracker::default(),
                observed_session_tokens: None,
                fg: None,
                agent_cwd: None,
                running_command: None,
                cwd,
                interactive: false,
                raw_input: false,
                shell: None,
                state_mtime: None,
                project_runtimes,
                _sub: sub,
                hook_token,
            },
        );
        self.refresh_repos(false, cx);
        let ws = &mut self.workspaces[ws_idx];
        ws.terminals.push(id);
        if ws.panes.is_empty() {
            ws.panes.push(id);
            ws.focused_pane = 0;
        }
        cx.notify();
        Some(id)
    }

    /// New terminal next to the focused one (same worktree), shown in the focused pane.
    pub fn new_terminal(
        &mut self,
        home: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let idx = self.active;
        let Some(ws) = self.workspaces.get(idx) else {
            return;
        };
        let home = home.unwrap_or_else(|| {
            ws.active_terminal()
                .and_then(|id| self.terms.get(&id))
                .map(|e| e.cwd.clone())
                .unwrap_or_else(|| dirs::home_dir().unwrap_or_default())
        });
        if let Some(id) = self.spawn_terminal(idx, home, None, window, cx) {
            self.show_terminal(id, window, cx);
        }
    }

    pub fn split_right(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let idx = self.active;
        let Some(ws) = self.workspaces.get(idx) else {
            return;
        };
        if ws.panes.len() >= MAX_PANES {
            return;
        }
        let home = ws
            .active_terminal()
            .and_then(|id| self.terms.get(&id))
            .map(|e| e.cwd.clone())
            .unwrap_or_else(|| dirs::home_dir().unwrap_or_default());
        if let Some(id) = self.spawn_terminal(idx, home, None, window, cx) {
            let ws = &mut self.workspaces[idx];
            if !ws.panes.contains(&id) {
                ws.panes.push(id);
            }
            ws.focused_pane = ws.panes.iter().position(|p| *p == id).unwrap_or(0);
            self.editor.full = false;
            self.focus_active_pane(window, cx);
        }
    }

    /// Put `id` in the focused pane of its workspace (switching workspace if needed).
    pub fn show_terminal(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws_idx) = self
            .workspaces
            .iter()
            .position(|w| w.terminals.contains(&id))
        else {
            return;
        };
        // Going to a terminal leaves the agent dashboard, Home and a full-size file.
        self.editor.full = false;
        self.dashboard = None;
        self.home.open = false;
        self.home.menu = None;
        if self.active_ws().and_then(|ws| ws.active_terminal()) != Some(id) {
            self.command_input.update(cx, |input, cx| {
                input.clear(cx);
            });
        }
        if ws_idx != self.active {
            self.activate_workspace(ws_idx, window, cx);
        }
        let ws = &mut self.workspaces[ws_idx];
        if let Some(pos) = ws.panes.iter().position(|p| *p == id) {
            ws.focused_pane = pos;
        } else if ws.panes.is_empty() {
            ws.panes.push(id);
            ws.focused_pane = 0;
        } else {
            let fp = ws.focused_pane.min(ws.panes.len() - 1);
            ws.panes[fp] = id;
            ws.focused_pane = fp;
        }
        if let Some(e) = self.terms.get_mut(&id) {
            e.tracker.acknowledge();
        }
        self.focus_active_pane(window, cx);
        cx.notify();
    }

    pub fn close_terminal(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        if self.quitting {
            return;
        }
        let running = self.terms.get(&id).is_some_and(|entry| {
            entry.view.read(cx).program_running()
                || telarterm_sys::tree(entry.view.read(cx).backend.shell_pid)
                    .into_iter()
                    .skip(1)
                    .any(|pid| {
                        telarterm_sys::name(pid).is_some_and(|name| !monitor::is_shell(&name))
                    })
        }) || self.terminal_port_count(id) > 0;
        if running {
            if self.modal.is_none() {
                self.open_modal(
                    ModalKind::CloseTerminal(id),
                    "Terminate the running process?",
                    "",
                    "",
                    window,
                    cx,
                );
            }
            return;
        }
        self.stop_terminal_processes(id, cx);
        self.remove_terminal(id, window, cx);
    }

    /// A close button click. With ⌘ held it closes without asking and stops what
    /// runs in the terminal, like confirming the dialog.
    pub(crate) fn close_terminal_clicked(
        &mut self,
        id: i64,
        modifiers: gpui::Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !modifiers.platform {
            return self.close_terminal(id, window, cx);
        }
        if self.quitting {
            return;
        }
        if self
            .modal
            .as_ref()
            .is_some_and(|m| matches!(m.kind, ModalKind::CloseTerminal(m) if m == id))
        {
            self.modal = None;
        }
        self.stop_terminal_processes(id, cx);
        self.remove_terminal(id, window, cx);
    }

    pub(crate) fn confirm_close_terminal(
        &mut self,
        id: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.modal = None;
        self.stop_terminal_processes(id, cx);
        self.remove_terminal(id, window, cx);
    }

    pub(crate) fn terminal_port_count(&self, id: i64) -> usize {
        self.ports
            .iter()
            .filter(|port| {
                port.owner == Some(id)
                    || self
                        .port_agent_owners
                        .get(&(port.port, port.pid))
                        .is_some_and(|(terminal, _)| *terminal == id)
            })
            .count()
    }

    pub(crate) fn stop_terminal_processes(&self, id: i64, cx: &Context<Self>) {
        let descendants = self.terms.get(&id).map(|entry| {
            telarterm_sys::tree(entry.view.read(cx).backend.shell_pid)
                .into_iter()
                .skip(1)
                .filter_map(telarterm_sys::identity)
                .collect::<Vec<_>>()
        });
        if let Some(entry) = self.terms.get(&id) {
            entry.view.read(cx).backend.terminate();
        }
        for identity in descendants.into_iter().flatten() {
            let _ = telarterm_sys::terminate_process(identity);
        }
        for port in self.ports.iter().filter(|port| {
            port.owner == Some(id)
                || self
                    .port_agent_owners
                    .get(&(port.port, port.pid))
                    .is_some_and(|(terminal, _)| *terminal == id)
        }) {
            let _ = telarterm_sys::terminate_listener(port.identity, port.port);
        }
    }

    fn remove_terminal(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(err) = self.store.remove_terminal(id) {
            self.banner = Some((true, format!("Could not close saved terminal: {err}")));
            cx.notify();
            return;
        }
        self.forget_terminal(id);
        for ws in &mut self.workspaces {
            ws.remove_terminal(id);
        }
        self.focus_active_pane(window, cx);
        cx.notify();
    }

    pub fn close_pane(&mut self, pane: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws) = self.workspaces.get_mut(self.active) else {
            return;
        };
        if ws.hide_pane(pane) {
            self.focus_active_pane(window, cx);
        }
    }

    pub fn cycle_tab(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws) = self.workspaces.get(self.active) else {
            return;
        };
        let n = ws.terminals.len() as isize;
        if n == 0 {
            return;
        }
        let cur = ws
            .active_terminal()
            .and_then(|a| ws.terminals.iter().position(|t| *t == a))
            .unwrap_or(0) as isize;
        let id = ws.terminals[(cur + delta).rem_euclid(n) as usize];
        self.show_terminal(id, window, cx);
    }

    /// Drops a terminal's runtime state, including its shell-integration state file.
    pub(crate) fn forget_terminal(&mut self, id: i64) {
        self.terms.remove(&id);
        self.clash_prompted.remove(&id);
        if let Some(integration) = &self.integration {
            integration.remove(id);
        }
        self.completion.awaiting_exit_remove(id);
    }

    /// Whether terminal `id` takes keys directly (a program owns it, or raw input).
    pub fn takes_raw_keys(&self, id: i64) -> bool {
        self.terms
            .get(&id)
            .is_some_and(|e| e.interactive || e.raw_input)
    }

    /// Toggles raw PTY input for the active terminal while its shell is idle.
    pub fn toggle_raw_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.active_ws().and_then(|ws| ws.active_terminal()) else {
            return;
        };
        let Some(entry) = self.terms.get_mut(&id) else {
            return;
        };
        entry.raw_input = !entry.raw_input;
        let locked = !(entry.interactive || entry.raw_input);
        entry
            .view
            .update(cx, |view, cx| view.set_input_locked(locked, cx));
        self.completion.reset();
        self.focus_active_pane(window, cx);
        cx.notify();
    }

    /// Keyboard goes to the running program, or to the composer while the shell is idle.
    pub fn focus_active_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal.is_some()
            || self.show_hook_picker
            || self.settings_panel.is_some()
            || self.show_commands
            || self.show_workspace_menu
            || self.workspace_menu.is_some()
        {
            return;
        }
        // The open dashboard keeps the keyboard; the panes under it stay as they were.
        if let Some(focus) = self.dashboard_focus() {
            window.focus(&focus);
            return;
        }
        // So does Home: typing goes to its composer.
        if self.home_open() {
            let draft = self.home.draft.read(cx).focus_handle(cx);
            window.focus(&draft);
            return;
        }
        // A full-size file has no terminal to type into: shortcuts and Esc only.
        if self.editor_full() {
            window.focus(&self.focus);
            return;
        }
        let Some(id) = self.active_ws().and_then(|w| w.active_terminal()) else {
            window.focus(&self.focus);
            return;
        };
        match self.terms.get(&id) {
            Some(e) if e.interactive || e.raw_input => window.focus(&e.view.focus_handle(cx)),
            Some(_) => {
                let focus = gpui::Focusable::focus_handle(self.command_input.read(cx), cx);
                window.focus(&focus);
            }
            None => {}
        }
    }

    /// Re-checks whether a program owns terminal `id`; on change, (un)locks its input,
    /// moves the keyboard if it is the active terminal, and shows/hides the composer.
    pub fn refresh_interactive(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.terms.get_mut(&id) else {
            return;
        };
        let running = entry.view.read(cx).program_running();
        if entry.interactive == running {
            return;
        }
        entry.interactive = running;
        let locked = !(running || entry.raw_input);
        entry.view.update(cx, |view, cx| {
            if running {
                view.last_output = std::time::Instant::now();
            }
            view.set_input_locked(locked, cx);
        });
        if running {
            // A program took over: no menu or ghost over a process that owns the keys.
            self.completion.reset();
            self.command_input.update(cx, |input, cx| {
                input.set_decorations(Default::default(), cx)
            });
        }
        let composer_focused = self.command_input.read(cx).is_focused(window);
        let active = self.active_ws().and_then(|ws| ws.active_terminal()) == Some(id);
        let view_focused = self
            .terms
            .get(&id)
            .is_some_and(|e| e.view.focus_handle(cx).is_focused(window));
        // Only move focus that is already on this terminal or its composer.
        if active && (composer_focused || view_focused) {
            self.focus_active_pane(window, cx);
        }
        cx.notify();
    }

    /// Terminal whose view currently has keyboard focus.
    pub fn focused_terminal(&self, window: &Window, cx: &gpui::App) -> Option<i64> {
        let ws = self.active_ws()?;
        ws.panes.iter().copied().find(|id| {
            self.terms
                .get(id)
                .is_some_and(|e| e.view.focus_handle(cx).is_focused(window))
        })
    }

    /// Keep `focused_pane` in sync when the user clicks into a pane.
    pub fn sync_focused_pane(&mut self, window: &Window, cx: &mut Context<Self>) {
        if let Some(id) = self.focused_terminal(window, cx) {
            let ws = &mut self.workspaces[self.active];
            if let Some(p) = ws.panes.iter().position(|x| *x == id) {
                ws.focused_pane = p;
            }
        }
        // Covers every route to a different target: pane clicks, splits, closes,
        // workspace changes and tabs. Never carry a draft into another process.
        let target = self.active_ws().and_then(|ws| ws.active_terminal());
        if self.command_target != target {
            self.command_target = target;
            self.completion.reset();
            self.command_input.update(cx, |input, cx| {
                input.clear(cx);
            });
        }
    }

    pub fn display_name(&self, id: i64, cx: &gpui::App) -> String {
        let Some(e) = self.terms.get(&id) else {
            return "?".into();
        };
        if let Some(n) = &e.rec.name {
            return n.clone();
        }
        if let Some(a) = e.agent_name(&self.registry) {
            return a.to_string();
        }
        if let Some(fg) = &e.fg {
            return fg
                .args
                .first()
                .map(|a| a.rsplit('/').next().unwrap_or(a).to_string())
                .unwrap_or_else(|| fg.name.clone());
        }
        let title = &e.view.read(cx).title;
        if !title.is_empty() {
            return title.clone();
        }
        e.cwd
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "shell".into())
    }

    /// Ports owned by terminal `id`.
    pub fn ports_of(&self, id: i64) -> Vec<&PortInfo> {
        self.ports.iter().filter(|p| p.owner == Some(id)).collect()
    }
}
