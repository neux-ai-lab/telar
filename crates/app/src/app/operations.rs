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
                            && t.active == idx
                        {
                            t.show_terminal(id, window, cx);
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
            ModalKind::NewWorktree { ref repo } => {
                if text.is_empty() {
                    self.modal = Some(modal);
                    return;
                }
                let repo = repo.clone();
                self.create_worktree(repo, text, window, cx);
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
        }
        self.focus_active_pane(window, cx);
        cx.notify();
    }

    pub fn remove_worktree(
        &mut self,
        repo: PathBuf,
        wt: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("Delete worktree {}?", wt.display()),
            Some("Runs `git worktree remove`. Fails if there are uncommitted changes."),
            &["Delete", "Cancel"],
            cx,
        );
        let git = self.git.clone();
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let worktree = wt.clone();
            let result = cx
                .background_executor()
                .spawn(async move { git.remove_worktree(&repo, &worktree, false) })
                .await;
            let _ = this.update_in(cx, |t, window, cx| {
                match result {
                    Ok(()) => {
                        let ids: Vec<i64> = t
                            .terms
                            .iter()
                            .filter(|(_, e)| e.cwd.starts_with(&wt))
                            .map(|(id, _)| *id)
                            .collect();
                        for id in ids {
                            t.close_terminal(id, window, cx);
                        }
                        t.refresh_repos(true, cx);
                        t.banner = Some((false, "Worktree deleted".into()));
                    }
                    Err(e) => t.banner = Some((true, format!("Could not delete: {e}"))),
                }
                cx.notify();
            });
        })
        .detach();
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
