//! Reference-inspired shell: toolbar, agent cards, inspector, composer and status bar.
//! Every status comes from live terminal/process/hook state, never demo content.

use super::*;

impl Telar {
    pub(super) fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        let next = !self.show_sidebar;
        match self
            .store
            .set("show_sidebar", if next { "true" } else { "false" })
        {
            Ok(()) => self.show_sidebar = next,
            Err(err) => {
                self.banner = Some((true, format!("Could not save sidebar preference: {err}")))
            }
        }
        cx.notify();
    }

    pub(super) fn toggle_inspector(&mut self, cx: &mut Context<Self>) {
        let next = !self.show_inspector;
        match self
            .store
            .set("show_inspector", if next { "true" } else { "false" })
        {
            Ok(()) => self.show_inspector = next,
            Err(err) => {
                self.banner = Some((true, format!("Could not save inspector preference: {err}")))
            }
        }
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
