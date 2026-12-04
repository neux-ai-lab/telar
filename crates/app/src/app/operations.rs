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
        let input = cx.new(|cx| TextInput::new(placeholder.to_string(), initial, cx));
        let sub = cx.subscribe_in(
            &input,
            window,
            |this, _input, ev: &InputEvent, window, cx| match ev {
                InputEvent::Submit(text) => this.submit_modal(text.clone(), window, cx),
                InputEvent::Cancel => this.dismiss_modal(window, cx),
                InputEvent::Changed | InputEvent::PasteRequest => {}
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
            self.dismiss_modal(window, cx);
            return;
        }
        let Some(modal) = self.modal.take() else {
            return;
        };
        match modal.kind {
            ModalKind::CloseTerminal(id) => self.confirm_close_terminal(id, window, cx),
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
        for entry in self.terms.values() {
            entry.view.read(cx).backend.terminate();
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
                let name = if text.is_empty() {
                    format!("Workspace {}", self.workspaces.len() + 1)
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
            kind @ (ModalKind::CloseTerminal(_)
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

    pub fn confirm_agent_hook(
        &mut self,
        agent: install::Agent,
        usage: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.installing_hook || !self.show_hook_picker {
            return;
        }
        self.close_agent_hook_picker(window, cx);
        self.installing_hook = true;
        let hook = self.hook_bin.clone();
        let path = if usage {
            install::claude_settings_path()
        } else {
            agent.path()
        };
        let title = if usage {
            "Enable Claude usage metrics?".to_owned()
        } else {
            format!("Install {} hooks?", agent.label())
        };
        let mut detail = format!(
            "Only {} will be configured:\n{}\n\nExisting settings are preserved. An existing file is backed up before writing.",
            agent.label(),
            path.display()
        );
        if usage {
            detail.push_str("\nThe status line sends context and quota to Telar only. Existing custom status lines are not changed.");
        }
        if agent == install::Agent::Codex {
            detail.push_str("\nOpen /hooks in Codex to review and trust the new hooks.");
        }
        let answer = window.prompt(
            PromptLevel::Info,
            &title,
            Some(&detail),
            &["Install", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let outcome = if answer.await == Ok(0) {
                Some(
                    cx.background_executor()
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
                        .await,
                )
            } else {
                None
            };
            let _ = this.update_in(cx, |t, _, cx| {
                t.installing_hook = false;
                if let Some((result, status)) = outcome {
                    t.hooks_status = status;
                    t.banner = Some(match result {
                        Ok(install::Outcome::Installed) if agent == install::Agent::Codex => (
                            false,
                            "Codex hooks installed. Restart Codex and review them with /hooks."
                                .into(),
                        ),
                        Ok(install::Outcome::Installed) => (
                            false,
                            format!(
                                "{} {} installed. Restart the agent.",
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
                }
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
