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
        self.show_workspace_menu = false;
        self.show_commands = false;
        let input = cx.new(|cx| TextInput::new(placeholder.to_string(), initial, cx));
        let sub = cx.subscribe_in(
            &input,
            window,
            |this, _input, ev: &InputEvent, window, cx| match ev {
                InputEvent::Submit(text) => this.submit_modal(text.clone(), window, cx),
                InputEvent::Cancel => this.dismiss_modal(window, cx),
                InputEvent::Changed => {}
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
                                t.banner = Some((
                                    false,
                                    format!("Worktree created at {}", path.display()),
                                ));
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
                            Err(e) => {
                                t.banner = Some((true, format!("git worktree add failed: {e}")))
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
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
        let hook = self.hook_bin.clone();
        let answer = window.prompt(
            PromptLevel::Info,
            "Install Telar hooks?",
            Some(&format!(
                "This will add {} to:\n• ~/.claude/settings.json (preserving your existing hooks)\n• ~/.codex/config.toml (notify)\n• ~/.config/opencode/plugins/telar.js\n\nA .telar-backup copy will be saved. Hooks do nothing outside Telar.",
                hook.display()
            )),
            &["Install", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let mut msgs = vec![];
            let mut err = false;
            for (name, r) in [
                (
                    "Claude",
                    install::install_claude(&install::claude_settings_path(), &hook),
                ),
                (
                    "Codex",
                    install::install_codex(&install::codex_config_path(), &hook),
                ),
                (
                    "opencode",
                    install::install_opencode(&install::opencode_plugin_path()),
                ),
            ] {
                match r {
                    Ok(install::Outcome::Installed) => msgs.push(format!("{name} ✓")),
                    Ok(install::Outcome::AlreadyInstalled) => {
                        msgs.push(format!("{name} (already installed)"))
                    }
                    Err(e) => {
                        err = true;
                        msgs.push(format!("{name}: {e}"))
                    }
                }
            }
            let _ = this.update(cx, |t, cx| {
                t.hooks_status = HooksStatus::read();
                t.banner = Some((
                    err,
                    format!("Hooks: {}. Restart running agents.", msgs.join(" · ")),
                ));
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
