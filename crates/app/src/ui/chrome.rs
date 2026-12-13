//! Window chrome: top bar, workspace menu, composer and status bar.
//! Every status comes from live terminal/process/hook state, never demo content.

use super::*;
use telarterm_complete::runtimes::{Runtime, RuntimeBadge};
use telarterm_workspace::Worktree;

fn context_badge(icon_path: &'static str, label: String, foreground: u32, bg: Hsla) -> Div {
    div()
        .flex()
        .items_center()
        .min_w_0()
        .gap(px(5.))
        .px(px(7.))
        .rounded(px(6.))
        .bg(bg)
        .text_color(c(foreground))
        .child(icon(icon_path, 12., c(foreground)))
        .child(div().min_w_0().truncate().child(label))
}

fn runtime_label(badge: &RuntimeBadge) -> String {
    badge.version.as_ref().map_or_else(
        || badge.runtime.label().to_owned(),
        |v| format!("{} {v}", badge.runtime.label()),
    )
}

struct RuntimeTooltip(Vec<String>);

impl gpui::Render for RuntimeTooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .px(px(9.))
            .py(px(6.))
            .rounded(px(6.))
            .bg(theme::overlay_surface())
            .text_color(c(ui::text()))
            .text_size(px(11.))
            .children(self.0.iter().cloned())
    }
}

fn runtime_context(badges: &[RuntimeBadge]) -> Div {
    const VISIBLE: usize = 2;
    div()
        .flex()
        .items_center()
        .min_w_0()
        .max_w(gpui::relative(0.5))
        .gap(px(5.))
        .h_full()
        .children(badges.iter().take(VISIBLE).map(|badge| {
            let color = match badge.runtime {
                Runtime::Rust => ui::orange(),
                Runtime::Node => ui::green(),
                Runtime::Python => ui::purple(),
                Runtime::Go => ui::blue(),
            };
            context_badge(
                icons::TERMINAL,
                runtime_label(badge),
                color,
                c(color).opacity(0.09),
            )
            .h_full()
        }))
        .when(badges.len() > VISIBLE, |d| {
            let hidden: Vec<_> = badges[VISIBLE..].iter().map(runtime_label).collect();
            d.child(
                div()
                    .id("extra-runtimes")
                    .flex_shrink_0()
                    .text_color(c(ui::muted()))
                    .child(format!("+{}", hidden.len()))
                    .tooltip(move |_, cx| cx.new(|_| RuntimeTooltip(hidden.clone())).into()),
            )
        })
}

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

    pub(super) fn toggle_keep_awake(&mut self, cx: &mut Context<Self>) {
        let next = self.keep_awake.is_none();
        let awake = if next {
            match crate::keep_awake::KeepAwake::start() {
                Ok(awake) => Some(awake),
                Err(err) => {
                    self.banner = Some((true, format!("Could not keep the screen awake: {err}")));
                    cx.notify();
                    return;
                }
            }
        } else {
            None
        };
        // The new state applies even if saving fails; it just won't survive a relaunch.
        if let Err(err) = self
            .store
            .set("keep_awake", if next { "true" } else { "false" })
        {
            self.banner = Some((true, format!("Could not save keep-awake preference: {err}")));
        }
        self.keep_awake = awake;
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
        self.terminal_location(id)
            .map(|(cwd, tree)| (cwd, tree.map(Worktree::label)))
            .unwrap_or_default()
    }

    fn terminal_location(&self, id: i64) -> Option<(String, Option<&Worktree>)> {
        let entry = self.terms.get(&id)?;
        let home = dirs::home_dir().unwrap_or_default();
        let cwd = entry
            .cwd
            .strip_prefix(&home)
            .map(|p| format!("~/{}", p.display()))
            .unwrap_or_else(|_| entry.cwd.display().to_string());
        let worktree = self
            .repo_of
            .get(&entry.cwd)
            .and_then(|r| r.as_ref())
            .and_then(|r| self.repos.get(r))
            .and_then(|trees| {
                trees
                    .iter()
                    .filter(|w| entry.cwd.starts_with(&w.path))
                    .max_by_key(|w| w.path.as_os_str().len())
            });
        Some((cwd, worktree))
    }

    pub(super) fn toggle_workspace_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.workspace_menu = None;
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
                c(ui::text()),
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
            .child(icon(
                path,
                17.,
                c(if on { ui::text() } else { ui::text2() }),
            ))
    }

    /// Lit in amber while on, so it is obvious the Mac will not sleep.
    fn keep_awake_toggle(on: bool) -> Stateful<Div> {
        let amber = c(ui::orange());
        div()
            .id("toggle-keep-awake")
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .w(px(32.))
            .h(px(30.))
            .rounded(px(8.))
            .border_1()
            .cursor_pointer()
            .map(|d| {
                if on {
                    d.border_color(amber.opacity(0.45))
                        .bg(amber.opacity(0.18))
                        .hover(move |s| s.bg(amber.opacity(0.26)))
                } else {
                    d.border_color(gpui::transparent_black())
                        .hover(|s| s.bg(theme::glass(0.08)))
                }
            })
            .child(icon(
                icons::COFFEE,
                17.,
                if on { amber } else { c(ui::text2()) },
            ))
    }

    pub(super) fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let ws = self.active_ws();
        let grouped = self.tabs_grouped;
        let split = ws.is_some_and(|w| w.panes.len() > 1);
        let awake = self.keep_awake.is_some();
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
            .bg(theme::surface(ui::glass()))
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
                    .track_scroll(&self.reorder.tabs)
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
                    .relative()
                    .children(self.render_inbox_badge(cx))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_inspector(cx))),
            )
            .child(
                Self::keep_awake_toggle(awake)
                    .tooltip(move |_, cx| {
                        workspace_menu::menu_tooltip(
                            if awake {
                                "Keeping screen awake · click to allow sleep"
                            } else {
                                "Keep screen awake"
                            },
                            cx,
                        )
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_keep_awake(cx))),
            )
            .child(
                Self::toolbar_toggle(
                    "toggle-agent-dashboard",
                    icons::LAYOUT_DASHBOARD,
                    self.dashboard_open(),
                )
                .tooltip(|_, cx| workspace_menu::menu_tooltip("Agent dashboard  ⌘⌥A", cx))
                .on_click(cx.listener(|this, _, window, cx| this.toggle_dashboard(window, cx))),
            )
            .child(
                button("commands", "")
                    .flex_shrink_0()
                    .child(icon(icons::SEARCH, 14., c(ui::text2())))
                    .child("Commands")
                    .child(kbd("⌘⇧P"))
                    .on_click(cx.listener(|this, _, window, cx| this.open_commands(window, cx))),
            )
            .child(
                icon_button("commands-settings", icons::SETTINGS, 30.)
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_settings(window, cx))),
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
                        .track_scroll(&self.reorder.switcher)
                        .p(px(6.))
                        .rounded(px(12.))
                        .bg(theme::overlay_surface())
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
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        use crate::app::completion::ComposerMode;
        const CONTEXT_LINE: f32 = 22.;
        const ROW_GAP: f32 = 5.;
        let id = ws.active_terminal();
        let context = id.and_then(|id| self.terminal_location(id));
        let runtimes = id.map_or(&[][..], |id| self.runtime_badges(id));
        let context_height = if context.is_some() {
            px(CONTEXT_LINE + ROW_GAP)
        } else {
            px(0.)
        };
        let menu = self.render_completion_menu(window, context_height, cx);
        let ai = self.completion.mode == ComposerMode::Ai;
        let focused = self.command_input.read(cx).is_focused(window);
        let focus_color = c(if ai { ui::purple() } else { ui::blue() });

        attachments::file_drop_target(div(), id, cx)
            .flex_shrink_0()
            .px(px(14.))
            .pt(px(8.))
            .pb(px(12.))
            .child(
                div()
                    .id("composer")
                    // Completion keys run before the text input's own handlers.
                    .capture_key_down(cx.listener(|this, ev, window, cx| {
                        if this.composer_key(ev, window, cx) {
                            cx.stop_propagation();
                        }
                    }))
                    .flex()
                    .flex_col()
                    .gap(px(ROW_GAP))
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .border_b_1()
                    .border_color(if focused {
                        focus_color.opacity(0.40)
                    } else {
                        theme::glass(0.07)
                    })
                    .bg(theme::glass(0.03))
                    .when_some(context, |d, (cwd, worktree)| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .h(px(CONTEXT_LINE))
                                .min_w_0()
                                .gap(px(6.))
                                .font_family(theme::mono())
                                .text_size(px(12.))
                                .line_height(px(CONTEXT_LINE))
                                .child(
                                    context_badge(
                                        icons::FOLDER,
                                        cwd,
                                        ui::blue(),
                                        c(ui::blue()).opacity(0.12),
                                    )
                                    .h_full(),
                                )
                                .when_some(worktree, |d, worktree| {
                                    d.child(
                                        context_badge(
                                            icons::GIT_BRANCH,
                                            worktree.label(),
                                            ui::text2(),
                                            c(ui::purple()).opacity(0.10),
                                        )
                                        .h_full()
                                        .max_w(gpui::relative(0.45)),
                                    )
                                    .when(
                                        !worktree.is_main,
                                        |d| {
                                            d.child(
                                                context_badge(
                                                    icons::GIT_FORK,
                                                    "Worktree".into(),
                                                    ui::muted(),
                                                    theme::glass(0.05),
                                                )
                                                .h_full()
                                                .flex_shrink_0()
                                                .text_size(px(11.)),
                                            )
                                        },
                                    )
                                })
                                .when(!runtimes.is_empty(), |d| d.child(runtime_context(runtimes))),
                        )
                    })
                    .when(id.is_some(), |d| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .font_family(theme::mono())
                                .text_size(px(13.))
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_color(c(if ai { ui::purple() } else { ui::green() }))
                                        .child(if ai { "✦" } else { "❯" }),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .relative()
                                        .child(self.command_input.clone())
                                        .children(menu),
                                )
                                .when(
                                    focused
                                        && !ai
                                        && !self.completion.menu.open
                                        && self.command_input.read(cx).has_ghost(),
                                    |d| d.child(div().flex_shrink_0().child(kbd("→"))),
                                )
                                .child(
                                    div()
                                        .debug_selector(|| "composer-mode-toggle".into())
                                        .id("composer-mode-toggle")
                                        .size(px(26.))
                                        .flex()
                                        .flex_shrink_0()
                                        .items_center()
                                        .justify_center()
                                        .rounded(px(5.))
                                        .cursor_pointer()
                                        .text_color(c(if ai { ui::purple() } else { ui::muted() }))
                                        .when(ai, |d| d.bg(c(ui::purple()).opacity(0.12)))
                                        .hover(|d| {
                                            d.bg(theme::glass(0.08)).text_color(c(ui::purple()))
                                        })
                                        .child("✦")
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, window, cx| {
                                                cx.stop_propagation();
                                                this.toggle_composer_mode(cx);
                                                window.focus(&gpui::Focusable::focus_handle(
                                                    &this.command_input,
                                                    cx,
                                                ));
                                            }),
                                        ),
                                ),
                        )
                    })
                    .when(id.is_none(), |d| {
                        d.child(
                            div()
                                .text_color(c(ui::muted()))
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
            .bg(theme::surface(ui::glass()))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_4()
            .px(px(14.))
            .border_t_1()
            .border_color(ui::divider())
            .font_family(theme::mono())
            .text_size(px(11.))
            .text_color(c(ui::muted()))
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
                        .text_color(c(ui::orange()))
                        .child("raw shell input · ⌘⇧I"),
                )
            })
            .child(
                div()
                    .text_color(c(ui::green()))
                    .child(format!("● {ports} ports")),
            )
            .child(
                div()
                    .text_color(c(ui::purple()))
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
            .child(env!("CARGO_PKG_VERSION"))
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
