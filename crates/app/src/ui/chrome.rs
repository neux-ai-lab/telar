//! Reference-inspired shell: toolbar, agent cards, inspector, composer and status bar.
//! Every status comes from live terminal/process/hook state, never demo content.

use super::*;

fn badge(text: impl Into<SharedString>) -> Div {
    div()
        .px_1p5()
        .py_0p5()
        .rounded_sm()
        .bg(theme::glass(0.05))
        .border_1()
        .border_color(theme::glass(0.10))
        .text_size(px(10.))
        .text_color(c(theme::p().subtext0))
        .child(text.into())
}

fn button(id: impl Into<ElementId>, text: &str) -> Stateful<Div> {
    div()
        .id(id.into())
        .flex()
        .items_center()
        .justify_center()
        .gap_2()
        .px_3()
        .py_1p5()
        .rounded_md()
        .border_1()
        .border_color(theme::glass(0.10))
        .bg(theme::glass(0.025))
        .text_xs()
        .cursor_pointer()
        .hover(|s| s.bg(theme::glass(0.08)))
        .when(!text.is_empty(), |d| d.child(text.to_string()))
}

fn elapsed(seconds: u64) -> String {
    if seconds < 60 {
        format!("{seconds}s")
    } else {
        format!("{}m {}s", seconds / 60, seconds % 60)
    }
}

impl Telar {
    pub(super) fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.show_sidebar = !self.show_sidebar;
        let _ = self.store.set(
            "show_sidebar",
            if self.show_sidebar { "true" } else { "false" },
        );
        cx.notify();
    }

    pub(super) fn toggle_inspector(&mut self, cx: &mut Context<Self>) {
        self.show_inspector = !self.show_inspector;
        let _ = self.store.set(
            "show_inspector",
            if self.show_inspector { "true" } else { "false" },
        );
        cx.notify();
    }

    pub(super) fn open_commands(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal.is_some() {
            return;
        }
        self.show_workspace_menu = false;
        self.show_commands = true;
        window.focus(&self.focus);
        cx.notify();
    }

    fn single_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ws) = self.workspaces.get_mut(self.active)
            && let Some(id) = ws.active_terminal()
        {
            // Hide other panes without closing their terminal processes.
            ws.panes = vec![id];
            ws.focused_pane = 0;
        }
        self.focus_active_pane(window, cx);
        cx.notify();
    }

    /// Current cwd / containing worktree from the background Git cache (no render-time I/O).
    pub(super) fn terminal_context(&self, id: i64) -> (String, Option<String>) {
        let Some(entry) = self.terms.get(&id) else {
            return (String::new(), None);
        };
        let home = dirs::home_dir().unwrap_or_default();
        let cwd = entry
            .cwd
            .strip_prefix(&home)
            .map(|p| format!("~/{}", p.display()))
            .unwrap_or_else(|_| entry.cwd.display().to_string());
        let branch = self
            .repo_of
            .get(&entry.cwd)
            .and_then(|r| r.as_ref())
            .and_then(|r| self.repos.get(r))
            .and_then(|trees| {
                trees
                    .iter()
                    .filter(|w| entry.cwd.starts_with(&w.path))
                    .max_by_key(|w| w.path.as_os_str().len())
            })
            .map(|w| w.label());
        (cwd, branch)
    }

    pub(super) fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let ws = self.active_ws();
        let accent = ws.map(|w| w.accent()).unwrap_or(theme::p().blue);
        let (running, waiting, done) = ws.map(|w| self.ws_attention(w)).unwrap_or_default();
        div()
            .h(px(48.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_2()
            .pr_3()
            .border_b_1()
            .border_color(theme::glass(0.08))
            // Native macOS traffic lights occupy the first 84px.
            .child(
                div()
                    .w(px(84.))
                    .h_full()
                    .flex_shrink_0()
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move()),
            )
            .child(
                button("workspace-menu", "")
                    .px_2()
                    .max_w(px(360.))
                    .bg(c(accent).opacity(0.10))
                    .border_color(c(accent).opacity(0.30))
                    .child(dot(c(accent)))
                    .child(
                        div()
                            .max_w(px(190.))
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(
                                ws.map(|w| w.rec.name.clone())
                                    .unwrap_or_else(|| "Workspaces".into()),
                            ),
                    )
                    .when(running > 0, |d| d.child(dot(c(theme::p().blue))))
                    .when(waiting > 0, |d| d.child(dot(c(theme::p().yellow))))
                    .when(done > 0, |d| d.child(dot(c(theme::p().green))))
                    .when(self.workspaces.len() > 1, |d| {
                        d.child(
                            div()
                                .text_size(px(10.))
                                .text_color(c(theme::p().overlay0))
                                .child(format!("+{}", self.workspaces.len() - 1)),
                        )
                    })
                    .child(div().text_color(c(theme::p().overlay0)).child("⌄"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.show_workspace_menu = !this.show_workspace_menu;
                        this.show_commands = false;
                        if this.show_workspace_menu {
                            window.focus(&this.focus);
                        } else {
                            this.focus_active_pane(window, cx);
                        }
                        cx.notify();
                    })),
            )
            .child(
                icon_button("toolbar-new-workspace", icon::PLUS, theme::p().overlay0).on_click(
                    cx.listener(|this, _, window, cx| this.new_workspace_dialog(window, cx)),
                ),
            )
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .on_mouse_down(MouseButton::Left, |event, window, _| {
                        if event.click_count == 2 {
                            window.titlebar_double_click();
                        } else {
                            window.start_window_move();
                        }
                    }),
            )
            .child(
                div()
                    .flex()
                    .gap_1()
                    .p_1()
                    .rounded_md()
                    .border_1()
                    .border_color(theme::glass(0.08))
                    .child(
                        icon_button("layout-single", "▣", theme::p().subtext0)
                            .when(ws.is_some_and(|w| w.panes.len() == 1), |d| {
                                d.bg(theme::glass(0.08))
                            })
                            .on_click(
                                cx.listener(|this, _, window, cx| this.single_pane(window, cx)),
                            ),
                    )
                    .child(
                        icon_button("layout-split", icon::SPLIT, theme::p().subtext0)
                            .when(ws.is_some_and(|w| w.panes.len() > 1), |d| {
                                d.bg(theme::glass(0.08))
                            })
                            .on_click(
                                cx.listener(|this, _, window, cx| this.split_right(window, cx)),
                            ),
                    ),
            )
            .child(
                button("sidebar-toggle", "◧")
                    .px_2()
                    .when(self.show_sidebar, |d| d.bg(theme::glass(0.06)))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx))),
            )
            .child(
                button("inspector-toggle", "◨")
                    .px_2()
                    .when(self.show_inspector, |d| d.bg(theme::glass(0.06)))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_inspector(cx))),
            )
            .child(
                button("commands", "Commands")
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(c(theme::p().overlay0))
                            .child("⌘⇧P"),
                    )
                    .on_click(cx.listener(|this, _, window, cx| this.open_commands(window, cx))),
            )
    }

    pub(super) fn render_workspace_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.show_workspace_menu {
            return None;
        }
        Some(
            div()
                .id("workspace-menu-backdrop")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .on_click(cx.listener(|this, _, window, cx| {
                    this.show_workspace_menu = false;
                    this.focus_active_pane(window, cx);
                    cx.notify();
                }))
                .child(
                    div()
                        .absolute()
                        .top(px(48.))
                        .left(px(84.))
                        .w(px(320.))
                        .max_h(px(480.))
                        .id("workspace-popover")
                        .overflow_y_scroll()
                        .p_2()
                        .rounded_lg()
                        .bg(theme::surface(0))
                        .border_1()
                        .border_color(theme::glass(0.14))
                        .shadow_lg()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(self.render_switcher(cx)),
                )
                .into_any_element(),
        )
    }

    pub(super) fn render_agents(
        &self,
        ws: &WorkspaceState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let agents: Vec<_> = ws
            .terminals
            .iter()
            .filter_map(|id| {
                self.terms
                    .get(id)
                    .filter(|e| e.tracker.agent_id.is_some())
                    .map(|e| (*id, e))
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .px_3()
            .py_3()
            .child(caption(format!("AGENTS  {}", agents.len())))
            .when(agents.is_empty(), |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(c(theme::p().overlay0))
                        .child("Run a coding agent in any terminal to see it here."),
                )
            })
            .children(agents.into_iter().map(|(id, entry)| {
                let focused = ws.active_terminal() == Some(id);
                let tracker = &entry.tracker;
                let color = tracker
                    .agent_id
                    .as_deref()
                    .and_then(|a| self.registry.get(a))
                    .map(|a| a.color_u32())
                    .unwrap_or(theme::p().blue);
                let (_, branch) = self.terminal_context(id);
                div()
                    .id(("agent-card", id as u64))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_2()
                    .rounded_lg()
                    .border_1()
                    .border_color(if focused {
                        c(color).opacity(0.40)
                    } else {
                        theme::glass(0.10)
                    })
                    .bg(if focused {
                        c(color).opacity(0.07)
                    } else {
                        theme::glass(0.02)
                    })
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::glass(0.06)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(dot(c(color)))
                            .child(
                                div()
                                    .flex_1()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(self.display_name(id, cx)),
                            )
                            .when_some(tracker.pid, |d, pid| {
                                d.child(
                                    div()
                                        .text_size(px(10.))
                                        .font_family(theme::mono())
                                        .text_color(c(theme::p().overlay0))
                                        .child(format!("pid {pid}")),
                                )
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .truncate()
                            .text_color(c(theme::p().subtext0))
                            .child(
                                tracker
                                    .detail
                                    .clone()
                                    .unwrap_or_else(|| tracker.state.label().into()),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
                            .truncate()
                            .font_family(theme::mono())
                            .text_color(c(theme::p().overlay0))
                            .child(format!(
                                "{} · {} subagents",
                                branch.unwrap_or_else(|| "no worktree".into()),
                                tracker.visible_subagents().count()
                            )),
                    )
                    .children(tracker.visible_subagents().map(|sub| {
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .pl_2()
                            .border_l_1()
                            .border_color(theme::glass(0.12))
                            .text_xs()
                            .child(dot(c(if sub.running {
                                theme::p().mauve
                            } else {
                                theme::p().green
                            })))
                            .child(div().flex_1().truncate().child(sub.label.clone()))
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(c(theme::p().overlay0))
                                    .child(if sub.running { "running" } else { "done" }),
                            )
                    }))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.show_terminal(id, window, cx)),
                    )
            }))
    }

    fn open_in_zed(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    std::process::Command::new("/usr/bin/open")
                        .args(["-a", "Zed"])
                        .arg(path)
                        .output()
                })
                .await;
            let error = match result {
                Ok(output) if output.status.success() => None,
                Ok(output) => Some(format!(
                    "Could not open Zed: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                )),
                Err(error) => Some(format!("Could not open Zed: {error}")),
            };
            if let Some(error) = error {
                let _ = this.update(cx, |this, cx| {
                    this.banner = Some((true, error));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn render_inspector(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.active_ws().and_then(|ws| ws.active_terminal());
        let entry = active.and_then(|id| self.terms.get(&id));
        let mut panel = div()
            .w(px(276.))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(theme::glass(0.08));
        let Some(entry) = entry else {
            return panel.child(
                div()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(caption("INSPECTOR"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(c(theme::p().overlay0))
                            .child("Select a terminal to inspect its session."),
                    ),
            );
        };
        let tracker = &entry.tracker;
        let id = active.unwrap();
        let (cwd, branch) = self.terminal_context(id);
        let is_agent = tracker.agent_id.is_some();
        let title = entry
            .agent_name(&self.registry)
            .unwrap_or("Terminal")
            .to_string();
        let mut contents = div()
            .id("inspector-content")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_5()
            .p_4()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(caption(if is_agent { "AGENT" } else { "TERMINAL" }))
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(div().text_sm().text_color(c(theme::p().subtext0)).child(
                        tracker.detail.clone().unwrap_or_else(|| {
                            if is_agent {
                                tracker.state.label().into()
                            } else {
                                "Interactive terminal session".into()
                            }
                        }),
                    ))
                    .child(
                        div()
                            .text_size(px(10.))
                            .font_family(theme::mono())
                            .text_color(c(theme::p().overlay0))
                            .child(if tracker.hooks_active {
                                format!(
                                    "hook · {}",
                                    tracker.last_hook.as_deref().unwrap_or("connected")
                                )
                            } else if is_agent {
                                "detected via process / screen".into()
                            } else {
                                "live PTY session".into()
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(caption("SESSION"))
                    .child(
                        div()
                            .text_xs()
                            .truncate()
                            .font_family(theme::mono())
                            .text_color(c(theme::p().subtext0))
                            .child(cwd),
                    )
                    .when_some(branch, |d, branch| {
                        d.child(
                            badge(format!("{}  {branch}", icon::BRANCH)).font_family(theme::mono()),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(dot(c(state_color(tracker.state))))
                            .child(div().text_xs().child(if is_agent {
                                tracker.state.label()
                            } else {
                                "connected"
                            }))
                            .when(is_agent, |d| {
                                d.child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(c(theme::p().overlay0))
                                        .child(elapsed(tracker.since.elapsed().as_secs())),
                                )
                            }),
                    ),
            );
        if is_agent {
            contents = contents.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(caption("SUBAGENTS"))
                    .when(tracker.visible_subagents().count() == 0, |d| {
                        d.child(div().text_xs().text_color(c(theme::p().overlay0)).child(
                            if tracker.hooks_active {
                                "No subagents reported."
                            } else {
                                "Install hooks to receive subagent events."
                            },
                        ))
                    })
                    .children(tracker.visible_subagents().map(|sub| {
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .p_2()
                            .rounded_md()
                            .bg(theme::glass(0.04))
                            .child(dot(c(if sub.running {
                                theme::p().mauve
                            } else {
                                theme::p().green
                            })))
                            .child(div().flex_1().truncate().text_xs().child(sub.label.clone()))
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(c(theme::p().overlay0))
                                    .child(if sub.running { "running" } else { "done" }),
                            )
                    })),
            );
            contents = contents.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(caption("FILES TOUCHED"))
                    .when(tracker.touched_files.is_empty(), |d| {
                        d.child(
                            div()
                                .text_xs()
                                .text_color(c(theme::p().overlay0))
                                .child("No file edits reported by hooks yet."),
                        )
                    })
                    .children(tracker.touched_files.iter().map(|path| {
                        let label = std::path::Path::new(path)
                            .strip_prefix(&entry.cwd)
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|_| path.clone());
                        div()
                            .text_xs()
                            .truncate()
                            .font_family(theme::mono())
                            .text_color(c(theme::p().subtext0))
                            .child(label)
                    }))
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(c(theme::p().overlay0))
                            .child("Observed edit hooks, not a Git diff."),
                    ),
            );
        }
        let path = entry.cwd.clone();
        panel = panel.child(contents).child(
            div()
                .p_4()
                .flex()
                .flex_col()
                .gap_2()
                .child(button("open-in-zed", "Open in Zed").w_full().on_click(
                    cx.listener(move |this, _, _, cx| this.open_in_zed(path.clone(), cx)),
                ))
                .child(
                    div()
                        .text_size(px(10.))
                        .text_center()
                        .text_color(c(theme::p().overlay0))
                        .child("Diff review · coming soon"),
                ),
        );
        panel
    }

    pub(super) fn render_composer(
        &self,
        ws: &WorkspaceState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let id = ws.active_terminal();
        let context = id.map(|id| self.terminal_context(id));
        div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap_2()
            .px_3()
            .py_3()
            .border_t_1()
            .border_color(theme::glass(0.08))
            .when_some(context, |d, (cwd, branch)| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .overflow_hidden()
                        .font_family(theme::mono())
                        .child(badge(cwd).max_w(px(420.)).truncate())
                        .when_some(branch, |d, branch| {
                            d.child(badge(format!("{}  {branch}", icon::BRANCH)).truncate())
                        })
                        .child(div().flex_1())
                        .child(
                            div()
                                .text_size(px(10.))
                                .text_color(c(theme::p().overlay0))
                                .child("Enter → active terminal"),
                        ),
                )
            })
            .when(id.is_some(), |d| d.child(self.command_input.clone()))
            .when(id.is_none(), |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(c(theme::p().overlay0))
                        .child("Open a terminal to send commands."),
                )
            })
            .when(id.is_some(), |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_size(px(10.))
                        .text_color(c(theme::p().overlay0))
                        .child("Direct PTY input · not an AI prompt")
                        .child(div().flex_1())
                        .child(
                            button("focus-terminal", "Focus terminal")
                                .py_0p5()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.focus_active_pane(window, cx)
                                })),
                        ),
                )
            })
    }

    pub(super) fn render_statusbar(&self, cx: &Context<Self>) -> impl IntoElement {
        let ws = self.active_ws();
        let id = ws.and_then(|ws| ws.active_terminal());
        let agents = ws
            .map(|ws| {
                ws.terminals
                    .iter()
                    .filter(|id| {
                        self.terms
                            .get(id)
                            .is_some_and(|e| e.tracker.agent_id.is_some())
                    })
                    .count()
            })
            .unwrap_or(0);
        let ports = self
            .ports
            .iter()
            .filter(|p| {
                p.owner
                    .is_some_and(|id| ws.is_some_and(|ws| ws.terminals.contains(&id)))
            })
            .count();
        let branch = id.and_then(|id| self.terminal_context(id).1);
        let grid = id
            .and_then(|id| self.terms.get(&id))
            .map(|e| e.view.read(cx).backend.size());
        div()
            .h(px(26.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_3()
            .px_3()
            .border_t_1()
            .border_color(theme::glass(0.08))
            .font_family(theme::mono())
            .text_size(px(10.))
            .text_color(c(theme::p().overlay0))
            .child(dot(c(ws.map(|w| w.accent()).unwrap_or(theme::p().blue))))
            .child(
                div().max_w(px(170.)).truncate().child(
                    ws.map(|w| w.rec.name.clone())
                        .unwrap_or_else(|| "Telar".into()),
                ),
            )
            .when_some(branch, |d, branch| {
                d.child(
                    div()
                        .max_w(px(210.))
                        .truncate()
                        .child(format!("{} {branch}", icon::BRANCH)),
                )
            })
            .child(
                div()
                    .text_color(c(theme::p().green))
                    .child(format!("{ports} ports")),
            )
            .child(
                div()
                    .text_color(c(theme::p().mauve))
                    .child(format!("{agents} agents")),
            )
            .child(div().flex_1())
            .when_some(ws, |d, ws| {
                d.child(format!(
                    "pane {}/{}",
                    if ws.panes.is_empty() {
                        0
                    } else {
                        ws.focused_pane + 1
                    },
                    ws.panes.len()
                ))
            })
            .when_some(grid, |d, grid| {
                d.child(format!("{}×{}", grid.cols, grid.rows))
            })
            .child("GPUI · Metal")
    }

    pub(super) fn render_commands(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.show_commands {
            return None;
        }
        let commands = [
            ("new-terminal", "New terminal", "⌘T"),
            ("split", "Split right", "⌘D"),
            ("single", "Single pane (keep terminals running)", ""),
            ("new-workspace", "New workspace", "⌘N"),
            ("open-folder", "Open folder in a terminal", "⌘O"),
            ("sidebar", "Toggle sidebar", "⌘⌥B"),
            ("inspector", "Toggle inspector", "⌘⌥I"),
            ("hooks", "Install agent hooks…", ""),
        ];
        Some(
            div()
                .id("command-backdrop")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_start()
                .justify_center()
                .pt(px(88.))
                .bg(c(0).opacity(0.65))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.show_commands = false;
                    this.focus_active_pane(window, cx);
                    cx.notify();
                }))
                .child(
                    div()
                        .id("command-menu")
                        .w(px(480.))
                        .h_auto()
                        .flex()
                        .flex_col()
                        .p_2()
                        .rounded_lg()
                        .bg(theme::surface(0))
                        .border_1()
                        .border_color(theme::glass(0.16))
                        .shadow_lg()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .px_3()
                                .py_2()
                                .flex()
                                .items_center()
                                .child(caption("COMMANDS"))
                                .child(div().flex_1())
                                .child(badge("Esc")),
                        )
                        .children(commands.into_iter().map(|(key, label, shortcut)| {
                            div()
                                .id(key)
                                .flex()
                                .items_center()
                                .px_3()
                                .py_2()
                                .rounded_md()
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::glass(0.06)))
                                .child(div().flex_1().child(label))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(c(theme::p().overlay0))
                                        .child(shortcut),
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.show_commands = false;
                                    match key {
                                        "new-terminal" => this.new_terminal(None, window, cx),
                                        "split" => this.split_right(window, cx),
                                        "single" => this.single_pane(window, cx),
                                        "new-workspace" => this.new_workspace_dialog(window, cx),
                                        "open-folder" => this.open_folder_dialog(window, cx),
                                        "sidebar" => this.toggle_sidebar(cx),
                                        "inspector" => this.toggle_inspector(cx),
                                        "hooks" => this.install_hooks(window, cx),
                                        _ => {}
                                    }
                                    this.focus_active_pane(window, cx);
                                    cx.notify();
                                }))
                        })),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::elapsed;

    #[test]
    fn duration_labels() {
        assert_eq!(elapsed(0), "0s");
        assert_eq!(elapsed(59), "59s");
        assert_eq!(elapsed(192), "3m 12s");
    }
}
