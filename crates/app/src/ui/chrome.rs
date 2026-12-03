//! Window chrome: top bar, workspace menu, composer and status bar.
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
        self.set_inspector(!self.show_inspector, cx);
    }

    pub(super) fn set_inspector(&mut self, show: bool, cx: &mut Context<Self>) {
        if show == self.show_inspector {
            return;
        }
        match self
            .store
            .set("show_inspector", if show { "true" } else { "false" })
        {
            Ok(()) => self.show_inspector = show,
            Err(err) => {
                self.banner = Some((
                    true,
                    format!("Could not save agent panel preference: {err}"),
                ))
            }
        }
        cx.notify();
    }

    pub(super) fn single_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    fn toggle_split(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_ws().is_some_and(|ws| ws.panes.len() > 1) {
            self.single_pane(window, cx);
        } else {
            self.split_right(window, cx);
        }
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

    pub(super) fn toggle_workspace_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_workspace_menu = !self.show_workspace_menu;
        self.show_commands = false;
        if self.show_workspace_menu {
            window.focus(&self.focus);
        } else {
            self.focus_active_pane(window, cx);
        }
        cx.notify();
    }

    /// One button that flips the top bar between "all tabs" and "grouped selector".
    /// Its icon shows the current mode.
    fn tab_mode_toggle(grouped: bool) -> Stateful<Div> {
        div()
            .id("toggle-tab-mode")
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .size(px(30.))
            .rounded(px(8.))
            .border_1()
            .border_color(theme::glass(0.10))
            .bg(theme::glass(0.05))
            .cursor_pointer()
            .hover(|s| s.bg(theme::glass(0.10)))
            .child(icon(
                if grouped {
                    icons::CHEVRONS_UP_DOWN
                } else {
                    icons::LAYOUT_GRID
                },
                16.,
                c(ui::TEXT),
            ))
    }

    fn toolbar_toggle(id: &'static str, path: &'static str, on: bool) -> Stateful<Div> {
        div()
            .id(id)
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .w(px(32.))
            .h(px(30.))
            .rounded(px(8.))
            .cursor_pointer()
            .when(on, |d| d.bg(theme::glass(0.12)))
            .hover(|s| s.bg(theme::glass(0.08)))
            .child(icon(path, 17., c(if on { ui::TEXT } else { ui::TEXT2 })))
    }

    pub(super) fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let ws = self.active_ws();
        let grouped = self.tabs_grouped;
        let split = ws.is_some_and(|w| w.panes.len() > 1);
        let tabs: Vec<AnyElement> = if grouped {
            ws.map(|ws| self.render_ws_selector(ws, cx).into_any_element())
                .into_iter()
                .collect()
        } else {
            self.workspaces
                .iter()
                .enumerate()
                .map(|(i, ws)| self.render_ws_tab(i, ws, cx).into_any_element())
                .collect()
        };
        div()
            .h(px(46.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(12.))
            .pr(px(14.))
            .border_b_1()
            .border_color(ui::divider())
            // Native macOS traffic lights sit here; the tab-mode toggle starts at 84px (72 + gap).
            .child(
                div()
                    .w(px(72.))
                    .h_full()
                    .flex_shrink_0()
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move()),
            )
            .child(
                Self::tab_mode_toggle(grouped).on_click(
                    cx.listener(move |this, _, _, cx| this.set_tabs_grouped(!grouped, cx)),
                ),
            )
            .child(
                div()
                    .id("ws-tabs")
                    .flex()
                    .items_center()
                    .gap_1()
                    .min_w_0()
                    .overflow_x_scroll()
                    .children(tabs)
                    .child(
                        icon_button("toolbar-new-workspace", icons::PLUS, 30.).on_click(
                            cx.listener(|this, _, window, cx| {
                                this.new_workspace_dialog(window, cx)
                            }),
                        ),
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
                Self::toolbar_toggle("toggle-split", icons::COLUMNS_2, split)
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_split(window, cx))),
            )
            .child(
                Self::toolbar_toggle("toggle-agent-panel", icons::BOT, self.show_inspector)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_inspector(cx))),
            )
            .child(
                button("commands", "")
                    .flex_shrink_0()
                    .child(icon(icons::SEARCH, 14., c(ui::TEXT2)))
                    .child("Commands")
                    .child(kbd("⌘⇧P"))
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
                        .id("workspace-popover")
                        .absolute()
                        .top(px(50.))
                        .left(px(126.))
                        .w(px(300.))
                        .max_h(px(480.))
                        .overflow_y_scroll()
                        .p(px(6.))
                        .rounded(px(12.))
                        .bg(c(ui::POPOVER).opacity(0.96))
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
        let menu = self.render_completion_menu(cx);
        let id = ws.active_terminal();
        let context = id.map(|id| self.terminal_context(id));
        let chip = |text: String, bg: Hsla, fg: u32| {
            div()
                .px_2()
                .py(px(2.))
                .rounded(px(6.))
                .bg(bg)
                .text_color(c(fg))
                .max_w(px(420.))
                .truncate()
                .child(text)
        };
        div()
            .flex_shrink_0()
            .px(px(14.))
            .pt(px(10.))
            .pb(px(14.))
            .border_t_1()
            .border_color(ui::divider())
            .when_some(context, |d, (cwd, branch)| {
                d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .mb_2()
                        .font_family(theme::mono())
                        .text_size(px(11.))
                        .child(chip(cwd, c(ui::BLUE).opacity(0.14), ui::BLUE))
                        .when_some(branch, |d, branch| {
                            d.child(chip(format!("⎇ {branch}"), theme::glass(0.06), ui::TEXT2))
                        }),
                )
            })
            .child(
                div()
                    .id("composer")
                    .relative()
                    // Completion keys (Tab, ↑↓, →, ⌃R…) run before the text input's own.
                    .capture_key_down(cx.listener(|this, ev, _, cx| {
                        if this.composer_key(ev, cx) {
                            cx.stop_propagation();
                        }
                    }))
                    .children(menu)
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px_3()
                    .py(px(10.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(theme::glass(0.12))
                    .bg(c(0).opacity(0.22))
                    .when(id.is_some(), |d| {
                        d.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .font_family(theme::mono())
                                .text_size(px(13.))
                                .child(self.command_input.clone()),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(11.))
                                .text_color(c(ui::MUTED))
                                .child("↵ send to terminal"),
                        )
                    })
                    .when(id.is_none(), |d| {
                        d.child(
                            div()
                                .text_color(c(ui::MUTED))
                                .child("Open a terminal to send commands."),
                        )
                    }),
            )
    }

    pub(super) fn render_statusbar(&self, cx: &Context<Self>) -> impl IntoElement {
        let ws = self.active_ws();
        let id = ws.and_then(|ws| ws.active_terminal());
        let agents = ws.map(|ws| self.ws_agents(ws).len()).unwrap_or(0);
        let ports = ws.map(|ws| self.ws_ports(ws).0.len()).unwrap_or(0);
        let branch = id.and_then(|id| self.terminal_context(id).1);
        let raw = id
            .and_then(|id| self.terms.get(&id))
            .is_some_and(|e| e.raw_input && !e.interactive);
        let grid = id
            .and_then(|id| self.terms.get(&id))
            .map(|e| e.view.read(cx).backend.size());
        div()
            .h(px(28.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_4()
            .px(px(14.))
            .border_t_1()
            .border_color(ui::divider())
            .font_family(theme::mono())
            .text_size(px(11.))
            .text_color(c(ui::MUTED))
            .whitespace_nowrap()
            .overflow_hidden()
            .when_some(ws, |d, ws| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(swatch(self.ws_color(ws.rec.id), 10.))
                        .child(div().max_w(px(170.)).truncate().child(ws.rec.name.clone())),
                )
            })
            .when_some(branch, |d, branch| {
                d.child(
                    div()
                        .max_w(px(210.))
                        .truncate()
                        .child(format!("⎇ {branch}")),
                )
            })
            .when(raw, |d| {
                d.child(
                    div()
                        .text_color(c(ui::ORANGE))
                        .child("raw shell input · ⌘⇧I"),
                )
            })
            .child(
                div()
                    .text_color(c(ui::GREEN))
                    .child(format!("● {ports} ports")),
            )
            .child(
                div()
                    .text_color(c(ui::PURPLE))
                    .child(format!("● {agents} agents")),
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
