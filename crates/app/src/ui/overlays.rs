//! Overlays presentation; no process or persistence I/O.
use super::*;

/// Pick a foreground with WCAG AA contrast against the (possibly user-themed) accent.
pub(super) fn accent_foreground(color: u32) -> u32 {
    let linear = |channel: u32| {
        let value = channel as f32 / 255.0;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    let luminance = 0.2126 * linear((color >> 16) & 0xff)
        + 0.7152 * linear((color >> 8) & 0xff)
        + 0.0722 * linear(color & 0xff);
    if luminance > 0.179 {
        0x111318
    } else {
        0xffffff
    }
}

/// Text and buttons of a modal that asks a question instead of taking input.
struct Confirm {
    body: String,
    secondary: &'static str,
    primary: &'static str,
    tertiary: Option<&'static str>,
    /// The primary action stops processes.
    destructive: bool,
    /// Enter runs the primary action and Esc the secondary one.
    keys: bool,
}

impl Telar {
    fn confirm_of(&self, kind: &ModalKind) -> Option<Confirm> {
        Some(match kind {
            ModalKind::CloseTerminal(id) => {
                let ports = self.terminal_port_count(*id);
                let body = if ports > 0 {
                    format!("Closing this terminal will stop its running process and {ports} server {}.", if ports == 1 { "port" } else { "ports" })
                } else {
                    "Closing this terminal will stop its running process.".into()
                };
                Confirm {
                    body,
                    secondary: "Cancel",
                    primary: "Terminate & close",
                    tertiary: None,
                    destructive: true,
                    keys: true,
                }
            }
            ModalKind::QuitApp => Confirm {
                body: "Quitting Telar will terminate these processes.".into(),
                secondary: "Cancel",
                primary: "Terminate & quit",
                tertiary: None,
                destructive: true,
                keys: true,
            },
            ModalKind::AgentClash { names, mover, .. } => {
                let later = self
                    .terms
                    .get(mover)
                    .and_then(|e| e.agent_name(&self.registry))
                    .unwrap_or("the later agent");
                Confirm {
                    body: format!(
                        "{} are working in the same checkout and may overwrite each other's \
                         changes. Keep working here, or move {later} to a new worktree.",
                        worktrees::join_names(names)
                    ),
                    secondary: "Keep working",
                    primary: "Move to worktree",
                    tertiary: None,
                    destructive: false,
                    keys: true,
                }
            }
            ModalKind::CloseWorkspace(id) => {
                let workspace = self.workspaces.iter().find(|ws| ws.rec.id == *id)?;
                let busy = workspace
                    .terminals
                    .iter()
                    .filter(|id| self.terms.get(id).is_some_and(|entry| entry.fg.is_some()))
                    .count();
                let processes = match busy {
                    0 => String::new(),
                    1 => " One running process will stop.".into(),
                    count => format!(" {count} running processes will stop."),
                };
                let ports: usize = workspace
                    .terminals
                    .iter()
                    .map(|id| self.terminal_port_count(*id))
                    .sum();
                let ports = if ports == 0 {
                    String::new()
                } else {
                    format!(" {ports} server ports will also be stopped.")
                };
                Confirm {
                    body: format!(
                        "Closing saves its {} terminals (folders, names, and layout) so you can reopen it later.{processes}{ports}",
                        workspace.terminals.len()
                    ),
                    secondary: "Cancel",
                    primary: "Close",
                    tertiary: Some("Delete permanently"),
                    destructive: false,
                    keys: true,
                }
            }
            ModalKind::DeleteClosedWorkspace(_) => Confirm {
                body: "This permanently removes the saved workspace, its terminals, folders, and layout.".into(),
                secondary: "Cancel",
                primary: "Delete permanently",
                tertiary: None,
                destructive: true,
                keys: true,
            },
            ModalKind::DuplicateWorkspaceName { .. } => Confirm {
                body: "A saved workspace has exactly this name. Do you want to reopen it or create another workspace with the same name?".into(),
                secondary: "Create new",
                primary: "Open saved",
                tertiary: None,
                destructive: false,
                keys: false,
            },
            ModalKind::InstallAgentHook { agent, usage } => {
                let update = self.hook_update_available(*agent, *usage);
                Confirm {
                body: format!("Only {} will be configured:\n{}\n\nExisting settings are preserved. An existing file is backed up before writing.{}", agent.label(), if *usage { telarterm_hooks::install::claude_settings_path() } else { agent.path() }.display(), if *usage { "\nThe status line sends context and quota to Telar only." } else { "" }),
                secondary: "Cancel",
                primary: if update { "Update" } else { "Install" },
                tertiary: None,
                destructive: false,
                keys: true,
            }
            }
            ModalKind::UninstallAgentHook(agent) => Confirm {
                body: format!("Only Telar-owned {} hook entries will be removed. Your other hooks and settings will be preserved. A backup is kept before changes.", agent.label()),
                secondary: "Cancel",
                primary: "Uninstall",
                tertiary: None,
                destructive: true,
                keys: true,
            },
            _ => return None,
        })
    }

    pub(super) fn render_modal(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let m = self.modal.as_ref()?;
        let (title, body) = match &m.kind {
            ModalKind::OpenPort(menu) => (
                port_dialog::title(menu),
                self.render_port_dialog(menu, cx)
                    // Keeps keyboard focus inside the dialog.
                    .child(hidden_input(m)),
            ),
            kind => (
                m.title.clone(),
                match self.confirm_of(kind) {
                    Some(confirm) => self.render_confirm(m, confirm, cx),
                    None => self.render_prompt(m, cx),
                },
            ),
        };
        Some(
            gpui::deferred(
                div()
                    .id("modal-backdrop")
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .flex()
                    .items_start()
                    .justify_center()
                    .pt(px(140.))
                    .bg(theme::modal_scrim())
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.dismiss_modal(window, cx)
                    }))
                    .child(
                        div()
                            .debug_selector(|| "modal".into())
                            .id("modal")
                            .w(px(440.))
                            .max_w_full()
                            .h_auto()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .p_4()
                            .map(floating)
                            .on_click(|_, _, cx| cx.stop_propagation())
                            // The port dialog's keys run before its hidden input's.
                            .capture_key_down(cx.listener(
                                |this, ev: &gpui::KeyDownEvent, window, cx| {
                                    if this.port_menu_key(ev, window, cx) {
                                        cx.stop_propagation();
                                    }
                                },
                            ))
                            .on_key_down(cx.listener(
                                |this, ev: &gpui::KeyDownEvent, window, cx| {
                                    if ev.keystroke.key.as_str() == "tab" {
                                        this.move_saved_workspace_selection(
                                            !ev.keystroke.modifiers.shift,
                                            cx,
                                        );
                                        window.focus_next();
                                        cx.stop_propagation();
                                    }
                                },
                            ))
                            .child(card_title(title))
                            .child(body),
                    ),
            )
            .with_priority(100),
        )
    }

    /// A question: what happens, then its answers.
    fn render_confirm(&self, m: &Modal, confirm: Confirm, cx: &mut Context<Self>) -> Div {
        let primary = if confirm.destructive {
            button_danger("modal-primary", confirm.primary)
        } else {
            button_primary("modal-primary", confirm.primary)
        };
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(card_text(confirm.body))
            // Keeps focus for Enter / Esc.
            .child(hidden_input(m))
            .child(
                card_actions()
                    // Away from the safe answers, where the pointer is not headed.
                    .when_some(confirm.tertiary, |d, tertiary| {
                        d.child(
                            button_quiet_danger("modal-tertiary", tertiary)
                                .debug_selector(|| "modal-tertiary".into())
                                .tab_index(0)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.modal_delete_choice(window, cx)
                                })),
                        )
                        .child(div().flex_1())
                    })
                    .when(!confirm.keys, |d| {
                        d.child(kbd("Esc to cancel")).child(div().flex_1())
                    })
                    .child(
                        focus_ring(button("modal-secondary", confirm.secondary))
                            .tab_index(0)
                            .when(confirm.keys, |d| d.child(button_key("Esc")))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.modal_choice(false, window, cx)
                            })),
                    )
                    .child(
                        primary
                            .debug_selector(|| "modal-primary".into())
                            .tab_index(0)
                            .when(confirm.keys, |d| d.child(button_key("↵")))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.modal_choice(true, window, cx)
                            })),
                    ),
            )
    }

    /// Asks for a name; a new workspace also offers the saved ones.
    fn render_prompt(&self, m: &Modal, cx: &mut Context<Self>) -> Div {
        let new_workspace = matches!(&m.kind, ModalKind::NewWorkspace);
        let query = if new_workspace {
            m.input.read(cx).text().to_owned()
        } else {
            String::new()
        };
        // Enter opens the highlighted saved workspace, if there is one.
        let opens_saved = new_workspace
            && self
                .saved_workspace_selection
                .is_some_and(|i| i < self.saved_workspace_matches(&query).len());
        let action = match &m.kind {
            _ if opens_saved => "Open saved",
            ModalKind::NewWorkspace | ModalKind::NewWorktree { .. } => "Create",
            _ => "Rename",
        };
        let name = query.trim().to_owned();
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(field().font_family(theme::mono()).child(m.input.clone()))
            .when(new_workspace && !self.closed.is_empty(), |d| {
                d.child(self.render_saved_workspaces(&query, self.saved_workspace_selection, cx))
            })
            .child(
                card_actions()
                    // Enter is taken by the selection: creating needs its own way.
                    .when(opens_saved && !name.is_empty(), |d| {
                        d.child(
                            focus_ring(button("create-workspace-anyway", ""))
                                .min_w_0()
                                .flex_shrink()
                                .tab_index(0)
                                .child(div().truncate().child(format!("Create “{name}”")))
                                .on_key_down(cx.listener(
                                    |this, ev: &gpui::KeyDownEvent, window, cx| {
                                        if matches!(ev.keystroke.key.as_str(), "enter" | "space") {
                                            cx.stop_propagation();
                                            this.create_workspace_from_modal(window, cx);
                                        }
                                    },
                                ))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.create_workspace_from_modal(window, cx)
                                })),
                        )
                        .child(div().flex_1())
                    })
                    .child(
                        focus_ring(button("modal-cancel", "Cancel"))
                            .tab_index(0)
                            .child(button_key("Esc"))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.dismiss_modal(window, cx)),
                            ),
                    )
                    .child(
                        button_primary("modal-submit", action)
                            .debug_selector(|| "modal-submit".into())
                            .tab_index(0)
                            .child(button_key("↵"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                let Some(modal) = &this.modal else {
                                    return;
                                };
                                let text = modal.input.read(cx).text().to_owned();
                                this.submit_modal(text, window, cx)
                            })),
                    ),
            )
    }
}

/// The input of a modal that takes no text, for its Enter and Esc.
fn hidden_input(m: &Modal) -> Div {
    div()
        .absolute()
        .size(px(1.))
        .opacity(0.)
        .child(m.input.clone())
}
