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
    hint: &'static str,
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
                    hint: "Enter to terminate · Esc to cancel",
                }
            }
            ModalKind::QuitApp => Confirm {
                body: "Quitting Telar will terminate these processes.".into(),
                secondary: "Cancel",
                primary: "Terminate & quit",
                tertiary: None,
                destructive: true,
                hint: "Enter to quit · Esc to cancel",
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
                    hint: "Enter to move · Esc to keep working",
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
                    hint: "Enter to close · Esc to cancel",
                }
            }
            ModalKind::DeleteClosedWorkspace(_) => Confirm {
                body: "This permanently removes the saved workspace, its terminals, folders, and layout.".into(),
                secondary: "Cancel",
                primary: "Delete permanently",
                tertiary: None,
                destructive: true,
                hint: "Enter to delete · Esc to cancel",
            },
            ModalKind::DuplicateWorkspaceName { .. } => Confirm {
                body: "A saved workspace has exactly this name. Do you want to reopen it or create another workspace with the same name?".into(),
                secondary: "Create new",
                primary: "Open saved",
                tertiary: None,
                destructive: false,
                hint: "Choose an action · Esc to cancel",
            },
            ModalKind::InstallAgentHook { agent, usage } => {
                let update = self.hook_update_available(*agent, *usage);
                Confirm {
                body: format!("Only {} will be configured:\n{}\n\nExisting settings are preserved. An existing file is backed up before writing.{}", agent.label(), if *usage { telarterm_hooks::install::claude_settings_path() } else { agent.path() }.display(), if *usage { "\nThe status line sends context and quota to Telar only." } else { "" }),
                secondary: "Cancel",
                primary: if update { "Update" } else { "Install" },
                tertiary: None,
                destructive: true,
                hint: if update {
                    "Enter to update · Esc to cancel"
                } else {
                    "Enter to install · Esc to cancel"
                },
            }
            }
            ModalKind::UninstallAgentHook(agent) => Confirm {
                body: format!("Only Telar-owned {} hook entries will be removed. Your other hooks and settings will be preserved. A backup is kept before changes.", agent.label()),
                secondary: "Cancel",
                primary: "Uninstall",
                tertiary: None,
                destructive: true,
                hint: "Enter to uninstall · Esc to cancel",
            },
            _ => return None,
        })
    }

    pub(super) fn render_modal(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let m = self.modal.as_ref()?;
        let confirm = self.confirm_of(&m.kind);
        let is_new_workspace = matches!(&m.kind, ModalKind::NewWorkspace);
        let query = if is_new_workspace {
            m.input.read(cx).text().to_owned()
        } else {
            String::new()
        };
        let has_saved_matches =
            is_new_workspace && !self.saved_workspace_matches(&query).is_empty();
        let selected_workspace = self.saved_workspace_selection;
        let port_menu = match &m.kind {
            ModalKind::OpenPort(menu) => Some(menu.as_ref().clone()),
            _ => None,
        };
        let title = port_menu
            .as_ref()
            .map(port_dialog::title)
            .unwrap_or_else(|| m.title.clone());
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
                .on_click(
                    cx.listener(|this, _: &ClickEvent, window, cx| this.dismiss_modal(window, cx)),
                )
                .child(
                    div()
                        .id("modal")
                        .w(px(440.))
                        .h_auto()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .p_4()
                        .rounded(px(14.))
                        .bg(theme::overlay_surface())
                        .border_1()
                        .border_color(theme::glass(0.14))
                        .shadow_lg()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        // The port dialog's keys run before its hidden input's.
                        .capture_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| {
                            if this.port_menu_key(ev, window, cx) {
                                cx.stop_propagation();
                            }
                        }))
                        .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| {
                            if ev.keystroke.key.as_str() == "tab" {
                                this.move_saved_workspace_selection(!ev.keystroke.modifiers.shift, cx);
                                window.focus_next();
                                cx.stop_propagation();
                            }
                        }))
                        .child(
                            div()
                                .text_size(px(15.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(title),
                        )
                        .when_some(port_menu, |d, menu| {
                            d.child(self.render_port_dialog(&menu, cx))
                                // Hidden input: keeps keyboard focus inside the dialog.
                                .child(div().size(px(1.)).opacity(0.).child(m.input.clone()))
                        })
                        .when_some(confirm, |d, confirm| {
                            let primary_color = if confirm.destructive {
                                ui::red()
                            } else {
                                ui::blue()
                            };
                            d.child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(c(ui::muted()))
                                    .child(confirm.body),
                            )
                            // Hidden input: keeps focus for Enter / Esc.
                            .child(div().size(px(1.)).opacity(0.).child(m.input.clone()))
                            .child(
                                div()
                                    .flex()
                                    .justify_end()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id("modal-secondary")
                                            .px_3()
                                            .py_2()
                                            .rounded(px(8.))
                                            .border_1()
                                            .border_color(theme::glass(0.22))
                                            .tab_index(0)
                                            .cursor_pointer()
                                            .bg(c(ui::panel()))
                                            .text_color(c(ui::text()))
                                            .child(confirm.secondary)
                                            .hover(|s| s.bg(theme::glass(0.12)))
                                            .focus(|s| s.border_color(c(ui::blue())))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.modal_choice(false, window, cx)
                                            })),
                                    )
                                    .child(
                                        div()
                                            .id("modal-primary")
                                            .px_3()
                                            .py_2()
                                            .rounded(px(8.))
                                            .border_1()
                                            .border_color(c(primary_color))
                                            .tab_index(0)
                                            .cursor_pointer()
                                            .bg(c(primary_color))
                                            .text_color(c(accent_foreground(primary_color)))
                                            .child(confirm.primary)
                                            .hover(|s| s.opacity(0.88))
                                            .focus(|s| s.border_color(c(ui::text())))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.modal_choice(true, window, cx)
                                            })),
                                    )
                                    .when_some(confirm.tertiary, |d, tertiary| {
                                        d.child(
                                            div()
                                                .id("modal-tertiary")
                                                .px_3()
                                                .py_2()
                                                .rounded(px(8.))
                                                .border_1()
                                                .border_color(c(ui::red()))
                                                .tab_index(0)
                                                .cursor_pointer()
                                                .bg(c(ui::red()))
                                                .text_color(c(accent_foreground(ui::red())))
                                                .child(tertiary)
                                                .hover(|s| s.opacity(0.88))
                                                .focus(|s| s.border_color(c(ui::text())))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.modal_delete_choice(window, cx)
                                                })),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(c(ui::muted()))
                                    .child(confirm.hint),
                            )
                        })
                        .when(self.confirm_of(&m.kind).is_none() && !matches!(&m.kind, ModalKind::OpenPort(_)), |d| {
                            d.when(is_new_workspace, |d| {
                                d.child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(c(ui::muted()))
                                        .child("Workspace name or search saved workspaces"),
                                )
                            })
                            .child(
                                div()
                                    .px_3()
                                    .py(px(10.))
                                    .rounded(px(10.))
                                    .border_1()
                                    .border_color(c(ui::blue()).opacity(0.45))
                                    .bg(c(ui::glass()))
                                    .font_family(theme::mono())
                                    .text_size(px(13.))
                                    .child(m.input.clone()),
                            )
                            .child(div().text_size(px(11.)).text_color(c(ui::muted())).child(
                                if is_new_workspace && has_saved_matches {
                                    "Tab to select a saved workspace · Enter opens selection; otherwise creates · Esc cancels"
                                } else if is_new_workspace {
                                    "Enter creates workspace · Esc cancels"
                                } else {
                                    "Enter to confirm · Esc to cancel"
                                },
                            ))
                            .when(is_new_workspace, |d| {
                                d.child(self.render_saved_workspaces(
                                    &query,
                                    selected_workspace,
                                    cx,
                                ))
                            })
                            .when(
                                is_new_workspace && has_saved_matches && !query.trim().is_empty(),
                                |d| {
                                    d.child(
                                        div()
                                            .id("create-workspace-anyway")
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .min_h(px(32.))
                                            .px_3()
                                            .rounded(px(8.))
                                            .cursor_pointer()
                                            .focusable()
                                            .tab_index(0)
                                            .bg(c(ui::blue()).opacity(0.2))
                                            .text_size(px(11.))
                                            .child(format!(
                                                "Create new workspace “{}”",
                                                query.trim()
                                            ))
                                            .on_key_down(cx.listener(
                                                |this, ev: &gpui::KeyDownEvent, window, cx| {
                                                    if matches!(
                                                        ev.keystroke.key.as_str(),
                                                        "enter" | "space"
                                                    ) {
                                                        cx.stop_propagation();
                                                        this.create_workspace_from_modal(
                                                            window, cx,
                                                        );
                                                    }
                                                },
                                            ))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.create_workspace_from_modal(window, cx)
                                            })),
                                    )
                                },
                            )
                        }),
                ),
            ).with_priority(100),
        )
    }
}
