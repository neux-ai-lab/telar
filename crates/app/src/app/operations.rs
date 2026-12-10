//! Dialogs, Git operations and external integrations.
use super::*;

impl Telar {
    // ---------- worktrees ----------

    pub fn open_modal(
        &mut self,
        kind: ModalKind,
        title: &str,
        placeholder: &str,
        initial: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_hook_picker = false;
        self.workspace_menu = None;
        self.show_workspace_menu = false;
        self.show_commands = false;
        if matches!(&kind, ModalKind::NewWorkspace) {
            self.saved_workspace_selection = None;
        }
        let input = cx.new(|cx| {
            let input = TextInput::new(placeholder.to_string(), initial, cx);
            if matches!(&kind, ModalKind::NewWorkspace) {
                input.with_tab_stop()
            } else {
                input
            }
        });
        let sub = cx.subscribe_in(
            &input,
            window,
            |this, _input, ev: &InputEvent, window, cx| match ev {
                InputEvent::Submit(text) => this.submit_modal(text.clone(), window, cx),
                InputEvent::Cancel => this.dismiss_modal(window, cx),
                InputEvent::Changed => {
                    if matches!(
                        this.modal.as_ref().map(|modal| &modal.kind),
                        Some(ModalKind::NewWorkspace)
                    ) {
                        this.saved_workspace_selection = None;
                        cx.notify();
                    }
                }
                InputEvent::PasteRequest => {}
            },
        );
        window.focus(&input.focus_handle(cx));
        self.modal = Some(Modal {
            kind,
            title: title.into(),
            input,
            _sub: sub,
        });
        cx.notify();
    }

    /// `git worktree add` for `branch` (created if missing), then a terminal in it.
    pub(crate) fn create_worktree(
        &mut self,
        repo: PathBuf,
        text: String,
        launch: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let workspace_id = self.active_ws().map(|ws| ws.rec.id);
        let git = self.git.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { git.add_worktree(&repo, &text) })
                .await;
            let _ = this.update_in(cx, |t, window, cx| {
                match result {
                    Ok(path) => {
                        t.refresh_repos(true, cx);
                        t.banner = Some((false, format!("Worktree created at {}", path.display())));
                        // Completion belongs to the originating workspace,
                        // never to one selected while Git was running.
                        if let Some(idx) = t
                            .workspaces
                            .iter()
                            .position(|w| Some(w.rec.id) == workspace_id)
                            && let Some(id) = t.spawn_terminal(idx, path, None, window, cx)
                        {
                            // "Move to a new worktree": start the same agent CLI there.
                            if let Some(command) = &launch
                                && let Some(entry) = t.terms.get(&id)
                            {
                                entry.view.read(cx).write_str(&format!("{command}\r"));
                            }
                            if t.active == idx {
                                t.show_terminal(id, window, cx);
                            }
                        }
                    }
                    Err(e) => t.banner = Some((true, format!("git worktree add failed: {e}"))),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn dismiss_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.modal = None;
        self.focus_active_pane(window, cx);
        cx.notify();
    }

    /// Button choice of a confirmation modal: `primary` is the highlighted action.
    pub(crate) fn modal_choice(
        &mut self,
        primary: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !primary {
            if let Some(Modal {
                kind: ModalKind::DuplicateWorkspaceName { name, .. },
                ..
            }) = self.modal.take()
            {
                self.add_workspace(&name, window, cx);
                return;
            }
            self.dismiss_modal(window, cx);
            return;
        }
        let Some(modal) = self.modal.take() else {
            return;
        };
        match modal.kind {
            ModalKind::CloseTerminal(id) => self.confirm_close_terminal(id, window, cx),
            ModalKind::CloseWorkspace(id) => {
                if let Some(idx) = self.workspaces.iter().position(|ws| ws.rec.id == id) {
                    self.do_close_workspace(idx, false, window, cx);
                }
            }
            ModalKind::DeleteClosedWorkspace(id) => {
                self.do_delete_closed_workspace(id, cx);
                self.focus_active_pane(window, cx);
            }
            ModalKind::DuplicateWorkspaceName { id, .. } => {
                if let Some(index) = self.closed.iter().position(|workspace| workspace.id == id) {
                    self.reopen_workspace(id, window, cx);
                    let _ = index;
                }
            }
            ModalKind::OpenPort { port, .. } => self.open_in_browser(port, cx),
            ModalKind::InstallAgentHook { agent, usage } => {
                self.execute_agent_hook_install(agent, usage, window, cx)
            }
            ModalKind::UninstallAgentHook(agent) => {
                self.execute_agent_hook_uninstall(agent, window, cx)
            }
            ModalKind::QuitApp => {
                self.quit_confirmed = true;
                cx.quit();
            }
            ModalKind::AgentClash { repo, mover, .. } => {
                self.move_agent_to_worktree(repo, mover, window, cx);
                if self.modal.is_none() {
                    self.focus_active_pane(window, cx);
                }
            }
            kind => self.modal = Some(Modal { kind, ..modal }),
        }
        cx.notify();
    }

    pub(crate) fn modal_delete_choice(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(modal) = self.modal.take() else {
            return;
        };
        match modal.kind {
            ModalKind::CloseWorkspace(id) => {
                if let Some(idx) = self.workspaces.iter().position(|ws| ws.rec.id == id) {
                    self.do_close_workspace(idx, true, window, cx);
                }
            }
            ModalKind::DeleteClosedWorkspace(id) => self.do_delete_closed_workspace(id, cx),
            kind => self.modal = Some(Modal { kind, ..modal }),
        }
        cx.notify();
    }

    pub(crate) fn move_saved_workspace_selection(&mut self, down: bool, cx: &mut Context<Self>) {
        let Some(modal) = self.modal.as_ref() else {
            return;
        };
        if !matches!(&modal.kind, ModalKind::NewWorkspace) {
            return;
        }
        let query = modal.input.read(cx).text().to_owned();
        let matches = self.saved_workspace_matches(&query);
        if matches.is_empty() {
            self.saved_workspace_selection = None;
        } else {
            let len = matches.len();
            self.saved_workspace_selection = Some(match self.saved_workspace_selection {
                None => 0,
                Some(current) if down => (current + 1) % len,
                Some(current) => current.wrapping_add(len - 1) % len,
            });
        }
        cx.notify();
    }

    pub(crate) fn create_workspace_from_modal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(modal) = self.modal.take() else {
            return;
        };
        if !matches!(&modal.kind, ModalKind::NewWorkspace) {
            self.modal = Some(modal);
            return;
        }
        let text = modal.input.read(cx).text().trim().to_owned();
        let name = if text.is_empty() {
            self.next_workspace_name()
        } else {
            text
        };
        self.add_workspace(&name, window, cx);
    }

    /// Quit Telar, first asking when terminals still run programs. Returns
    /// whether the window may close right away.
    pub(crate) fn request_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.quitting || self.quit_confirmed {
            return true;
        }
        let running = self
            .terms
            .values()
            .filter(|e| e.view.read(cx).program_running())
            .count();
        if running == 0 {
            cx.quit();
            return true;
        }
        if !matches!(
            self.modal.as_ref().map(|m| &m.kind),
            Some(ModalKind::QuitApp)
        ) {
            let title = if running == 1 {
                "1 terminal is still running a process".to_string()
            } else {
                format!("{running} terminals are still running processes")
            };
            self.open_modal(ModalKind::QuitApp, &title, "", "", window, cx);
        }
        false
    }

    /// Signals every terminal's processes; called once Telar is quitting.
    pub(crate) fn terminate_processes(&self, cx: &mut Context<Self>) {
        for id in self.terms.keys().copied().collect::<Vec<_>>() {
            self.stop_terminal_processes(id, cx);
        }
    }

    pub(super) fn submit_modal(
        &mut self,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = text.trim().to_string();
        let Some(modal) = self.modal.take() else {
            return;
        };
        match modal.kind {
            ModalKind::NewWorkspace => {
                if !text.is_empty() {
                    let matches = self.saved_workspace_matches(&text);
                    if let Some(id) = self
                        .saved_workspace_selection
                        .and_then(|i| matches.get(i))
                        .copied()
                    {
                        self.reopen_workspace(id, window, cx);
                        return;
                    }
                    if let Some(id) = self.saved_workspace_name_matches_exact(&text) {
                        self.modal = Some(Modal {
                            kind: ModalKind::DuplicateWorkspaceName {
                                id,
                                name: text.clone(),
                            },
                            title: format!("Workspace ‘{text}’ already exists"),
                            input: modal.input,
                            _sub: modal._sub,
                        });
                        cx.notify();
                        return;
                    }
                }
                let name = if text.is_empty() {
                    self.next_workspace_name()
                } else {
                    text
                };
                self.add_workspace(&name, window, cx);
                return;
            }
            ModalKind::NewWorktree {
                ref repo,
                ref launch,
            } => {
                if text.is_empty() {
                    self.modal = Some(modal);
                    return;
                }
                let (repo, launch) = (repo.clone(), launch.clone());
                self.create_worktree(repo, text, launch, window, cx);
            }
            ModalKind::RenameTerminal(id) => {
                let name = (!text.is_empty()).then_some(text);
                match self.store.rename_terminal(id, name.as_deref()) {
                    Ok(()) => {
                        if let Some(e) = self.terms.get_mut(&id) {
                            e.rec.name = name;
                        }
                    }
                    Err(err) => {
                        self.banner = Some((true, format!("Could not rename terminal: {err}")))
                    }
                }
            }
            ModalKind::RenameWorkspace(id) => {
                if !text.is_empty() {
                    match self.store.rename_workspace(id, &text) {
                        Ok(()) => {
                            if let Some(w) = self.workspaces.iter_mut().find(|w| w.rec.id == id) {
                                w.rec.name = text;
                            }
                        }
                        Err(err) => {
                            self.banner = Some((true, format!("Could not rename workspace: {err}")))
                        }
                    }
                }
            }
            kind @ ModalKind::DuplicateWorkspaceName { .. } => {
                self.modal = Some(Modal { kind, ..modal });
                return;
            }
            kind @ (ModalKind::CloseTerminal(_)
            | ModalKind::CloseWorkspace(_)
            | ModalKind::DeleteClosedWorkspace(_)
            | ModalKind::OpenPort { .. }
            | ModalKind::InstallAgentHook { .. }
            | ModalKind::UninstallAgentHook(_)
            | ModalKind::QuitApp
            | ModalKind::AgentClash { .. }) => {
                self.modal = Some(Modal { kind, ..modal });
                self.modal_choice(true, window, cx);
                return;
            }
        }
        self.focus_active_pane(window, cx);
        cx.notify();
    }

    // ---------- ports ----------

    pub(crate) fn open_port_modal(
        &mut self,
        port: u16,
        detail: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_modal(
            ModalKind::OpenPort { port, detail },
            "Open port in browser?",
            "",
            "",
            window,
            cx,
        );
    }

    pub fn kill_port(&mut self, port: PortInfo, window: &mut Window, cx: &mut Context<Self>) {
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("Stop :{} ({})?", port.port, port.cmd),
            Some(&format!("Sends SIGTERM to PID {}.", port.pid)),
            &["Stop", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let result = cx
                .background_executor()
                .spawn(async move { telarterm_sys::terminate_listener(port.identity, port.port) })
                .await;
            let _ = this.update(cx, |t, cx| {
                t.banner = Some(match result {
                    Ok(()) => (false, "Stop requested; waiting for process scan".into()),
                    Err(err) => (true, format!("Could not stop listener: {err}")),
                });
                cx.notify();
            });
        })
        .detach();
    }

    // ---------- hooks ----------

    pub fn install_hooks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal.is_some() {
            return;
        }
        self.show_commands = false;
        self.show_workspace_menu = false;
        self.workspace_menu = None;
        self.show_color_menu = false;
        self.show_hook_picker = true;
        window.focus(&self.focus);
        let hook = self.hook_bin.clone();
        cx.spawn(async move |this, cx| {
            let status = cx
                .background_executor()
                .spawn(async move { HooksStatus::read(&hook) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if !this.installing_hook {
                    this.hooks_status = status;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub fn close_agent_hook_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_hook_picker = false;
        self.focus_active_pane(window, cx);
        cx.notify();
    }

    /// Telar's hooks (or Claude usage metrics, with `usage`) are installed but
    /// out of date, so acting on them is an update rather than an install.
    pub fn hook_update_available(&self, agent: install::Agent, usage: bool) -> bool {
        let status = if usage {
            self.hooks_status.claude_usage
        } else {
            install::Agent::ALL
                .iter()
                .position(|a| *a == agent)
                .map(|index| self.hooks_status.agents[index])
        };
        status == Some(install::Status::UpdateAvailable)
    }

    pub fn confirm_agent_hook(
        &mut self,
        agent: install::Agent,
        usage: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.installing_hook {
            return;
        }
        if self.show_hook_picker {
            self.show_hook_picker = false;
        }
        let title = if usage {
            "Enable Claude usage metrics?".to_owned()
        } else {
            let index = install::Agent::ALL
                .iter()
                .position(|a| *a == agent)
                .unwrap_or(0);
            format!(
                "{} {} hooks?",
                if self.hooks_status.agents[index] == install::Status::UpdateAvailable {
                    "Update"
                } else {
                    "Install"
                },
                agent.label()
            )
        };
        self.open_modal(
            ModalKind::InstallAgentHook { agent, usage },
            &title,
            "",
            "",
            window,
            cx,
        );
    }

    fn execute_agent_hook_install(
        &mut self,
        agent: install::Agent,
        usage: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let verb = if self.hook_update_available(agent, usage) {
            "updated"
        } else {
            "installed"
        };
        self.installing_hook = true;
        self.focus_active_pane(window, cx);
        let hook = self.hook_bin.clone();
        let path = if usage {
            install::claude_settings_path()
        } else {
            agent.path()
        };
        cx.spawn_in(window, async move |this, cx| {
            let (result, status) = cx
                .background_executor()
                .spawn(async move {
                    let result = if !hook.is_file() {
                        Err(anyhow::anyhow!(
                            "telar-hook is missing; build or reinstall Telar"
                        ))
                    } else if usage {
                        install::install_claude_usage(&path, &hook)
                    } else {
                        agent.install_at(&path, &hook)
                    };
                    (result, HooksStatus::read(&hook))
                })
                .await;
            let _ = this.update_in(cx, |t, _, cx| {
                t.installing_hook = false;
                t.hooks_status = status;
                t.pending_hook_nudge = None;
                t.banner = Some(match result {
                    Ok(install::Outcome::Installed) if agent == install::Agent::Codex => (
                        false,
                        format!("Codex hooks {verb}. Restart Codex and review them with /hooks."),
                    ),
                    Ok(install::Outcome::Installed) => (
                        false,
                        format!(
                            "{} {} {verb}. Restart the agent.",
                            agent.label(),
                            if usage { "usage metrics" } else { "hooks" }
                        ),
                    ),
                    Ok(install::Outcome::AlreadyInstalled) => {
                        (false, format!("{} is already configured.", agent.label()))
                    }
                    Err(error) => (
                        true,
                        format!("Could not configure {}: {error}", agent.label()),
                    ),
                });
                cx.notify();
            });
        })
        .detach();
    }

    pub fn uninstall_agent_hook(
        &mut self,
        agent: install::Agent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.installing_hook {
            return;
        }
        self.open_modal(
            ModalKind::UninstallAgentHook(agent),
            &format!("Uninstall {} hooks?", agent.label()),
            "",
            "",
            window,
            cx,
        );
    }

    fn execute_agent_hook_uninstall(
        &mut self,
        agent: install::Agent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.installing_hook = true;
        self.focus_active_pane(window, cx);
        let path = agent.path();
        let hook = self.hook_bin.clone();
        cx.spawn_in(window, async move |this, cx| {
            let (result, status) = cx
                .background_executor()
                .spawn(async move {
                    let result = agent.uninstall_at(&path, &hook);
                    (result, HooksStatus::read(&hook))
                })
                .await;
            let _ = this.update_in(cx, |t, _, cx| {
                t.installing_hook = false;
                t.hooks_status = status;
                t.banner = Some(match result {
                    Ok(true) => (false, format!("{} hooks removed.", agent.label())),
                    Ok(false) => (
                        false,
                        format!("No Telar hooks found for {}.", agent.label()),
                    ),
                    Err(err) => (
                        true,
                        format!("Could not uninstall {} hooks: {err}", agent.label()),
                    ),
                });
                cx.notify();
            });
        })
        .detach();
    }

    pub fn open_in_browser(&mut self, port: u16, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    telarterm_sys::command::run(
                        std::process::Command::new("/usr/bin/open")
                            .arg(format!("http://localhost:{port}")),
                        Duration::from_secs(5),
                        &telarterm_sys::command::Cancellation::default(),
                    )
                })
                .await;
            if !result.is_ok_and(|output| output.status.success()) {
                let _ = this.update(cx, |this, cx| {
                    this.banner = Some((true, "Could not open browser".into()));
                    cx.notify();
                });
            }
        })
        .detach();
    }
}
