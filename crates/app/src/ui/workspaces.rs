//! Workspace tabs, grouped selector and the workspace menu; no I/O.
use super::*;

impl Telar {
    pub(super) fn render_saved_workspaces(
        &self,
        query: &str,
        selected_index: Option<usize>,
        cx: &mut Context<Self>,
    ) -> Div {
        let normalized_query = query.trim().to_lowercase();
        let matches: Vec<_> = self
            .closed
            .iter()
            .filter(|workspace| {
                normalized_query.is_empty()
                    || workspace.name.to_lowercase().contains(&normalized_query)
            })
            .collect();
        let rows = matches.iter().enumerate().map(|(index, workspace)| {
            let id = workspace.id;
            div()
                .id(("saved-workspace-row", id as u64))
                .flex()
                .items_center()
                .gap(px(8.))
                .min_h(px(32.))
                .px_2()
                .rounded(px(7.))
                .cursor_pointer()
                .focusable()
                .tab_index(0)
                .when(Some(index) == selected_index, |d| {
                    d.bg(c(ui::blue()).opacity(0.14))
                })
                .hover(|s| s.bg(theme::glass(0.06)))
                .on_key_down(
                    cx.listener(move |this, ev: &gpui::KeyDownEvent, window, cx| {
                        if matches!(ev.keystroke.key.as_str(), "enter" | "space") {
                            cx.stop_propagation();
                            this.dismiss_modal(window, cx);
                            this.reopen_workspace(id, window, cx);
                        }
                    }),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.dismiss_modal(window, cx);
                    this.reopen_workspace(id, window, cx);
                }))
                .child(self.workspace_marker(workspace, 10.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(workspace.name.clone()),
                )
                .child(
                    div()
                        .id(("saved-workspace-reopen", id as u64))
                        .px_2()
                        .py_1()
                        .rounded(px(6.))
                        .cursor_pointer()
                        .focusable()
                        .tab_index(0)
                        .text_size(px(11.))
                        .text_color(c(ui::text2()))
                        .hover(|s| s.bg(theme::glass(0.08)).text_color(c(ui::text())))
                        .child("Reopen")
                        .on_key_down(cx.listener(
                            move |this, ev: &gpui::KeyDownEvent, window, cx| {
                                if matches!(ev.keystroke.key.as_str(), "enter" | "space") {
                                    cx.stop_propagation();
                                    this.dismiss_modal(window, cx);
                                    this.reopen_workspace(id, window, cx);
                                }
                            },
                        ))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.dismiss_modal(window, cx);
                            this.reopen_workspace(id, window, cx);
                        })),
                )
                .child(
                    div()
                        .id(("saved-workspace-delete", id as u64))
                        .flex()
                        .items_center()
                        .gap(px(3.))
                        .px_2()
                        .py_1()
                        .rounded(px(6.))
                        .cursor_pointer()
                        .focusable()
                        .tab_index(0)
                        .text_size(px(11.))
                        .text_color(c(ui::red()))
                        .hover(|s| s.bg(c(ui::red()).opacity(0.14)))
                        .child(icon(icons::TRASH, 12., c(ui::red())))
                        .child("Delete")
                        .on_key_down(cx.listener(
                            move |this, ev: &gpui::KeyDownEvent, window, cx| {
                                if matches!(ev.keystroke.key.as_str(), "enter" | "space") {
                                    cx.stop_propagation();
                                    this.delete_closed_workspace(id, window, cx);
                                }
                            },
                        ))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.delete_closed_workspace(id, window, cx)
                        })),
                )
        });
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .pt_1()
            .child(section("Saved workspaces"))
            .when(self.closed.is_empty(), |d| {
                d.child(
                    div()
                        .px_2()
                        .py_1()
                        .text_size(px(11.))
                        .text_color(c(ui::muted()))
                        .child("No saved workspaces"),
                )
            })
            .when(!self.closed.is_empty(), |d| {
                if matches.is_empty() {
                    d.child(
                        div()
                            .px_2()
                            .py_1()
                            .text_size(px(11.))
                            .text_color(c(ui::muted()))
                            .child(format!("No saved workspaces match “{}”", query.trim())),
                    )
                } else {
                    d.child(
                        div()
                            .id("saved-workspace-list")
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .max_h(px(176.))
                            .overflow_y_scroll()
                            .children(rows),
                    )
                }
            })
    }

    /// "All" mode: one colored tab per open workspace.
    pub(super) fn render_ws_tab(
        &self,
        i: usize,
        ws: &WorkspaceState,
        name_max: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // While Home is open it is the selected tab.
        let on = i == self.active && !self.home_open();
        let id = ws.rec.id;
        let row = div()
            .id(("ws-tab", id as u64))
            // Names may be cut: the whole one is a hover away.
            .when(tab_fit::may_cut(&ws.rec.name, name_max), |d| {
                let name = ws.rec.name.clone();
                d.tooltip(move |_, cx| workspace_menu::menu_tooltip(name.clone(), cx))
            })
            .relative()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .h(px(30.))
            .px_3()
            .rounded_full()
            .cursor_pointer()
            .group("workspace-tab")
            .focusable()
            .tab_index(0)
            .when(on, |d| d.bg(theme::glass(0.13)).text_color(c(ui::text())))
            .when(!on, |d| {
                d.text_color(c(ui::muted()))
                    .hover(|s| s.bg(theme::glass(0.06)))
            })
            .child(self.workspace_marker(&ws.rec, 10.))
            .child(
                div()
                    .max_w(px(name_max))
                    .truncate()
                    .child(ws.rec.name.clone()),
            )
            .children(self.ws_attention(ws))
            .child(
                // Over the tab's end, not beside the name: the tab is as wide as
                // its content, and its opaque fill hides the text under it.
                icon_button_shape(("ws-tab-close", id as u64), icons::X, 18.)
                    .absolute()
                    .top(px(6.))
                    .right(px(6.))
                    .cursor_pointer()
                    .bg(theme::raised_solid())
                    .hover(|s| s.bg(theme::raised_solid().blend(theme::glass(0.16))))
                    .opacity(0.)
                    .group_hover("workspace-tab", |style| style.opacity(1.))
                    .focusable()
                    .tab_index(0)
                    .on_key_down(
                        cx.listener(move |this, ev: &gpui::KeyDownEvent, window, cx| {
                            if matches!(ev.keystroke.key.as_str(), "enter" | "space") {
                                cx.stop_propagation();
                                this.close_workspace(i, window, cx);
                            }
                        }),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.close_workspace(i, window, cx);
                    })),
            )
            .on_key_down(
                cx.listener(move |this, ev: &gpui::KeyDownEvent, window, cx| {
                    if matches!(ev.keystroke.key.as_str(), "enter" | "space") {
                        this.activate_workspace(i, window, cx);
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &gpui::MouseDownEvent, window, cx| {
                    this.open_workspace_context_menu(id, ev.position, window, cx);
                }),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.activate_workspace(i, window, cx)
            }));
        self.reorder_row(
            row,
            reorder::Row::Workspace(id),
            ws.rec.name.clone(),
            reorder::List::Tabs,
            cx,
        )
    }

    /// "Grouped" mode: the active workspace plus a count of the hidden ones.
    pub(super) fn render_ws_selector(
        &self,
        ws: &WorkspaceState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let id = ws.rec.id;
        let hidden = self.workspaces.len().saturating_sub(1);
        div()
            .id("workspace-menu")
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .h(px(30.))
            .pl_3()
            .pr(px(10.))
            .rounded_full()
            .bg(theme::glass(0.13))
            .cursor_pointer()
            .hover(|s| s.bg(theme::glass(0.18)))
            .child(self.workspace_marker(&ws.rec, 10.))
            .child(
                div()
                    .max_w(px(220.))
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(ws.rec.name.clone()),
            )
            .children(self.ws_attention(ws))
            .when(hidden > 0, |d| {
                d.child(
                    div()
                        .pl_1()
                        .text_size(px(11.))
                        .text_color(c(ui::muted()))
                        .child(format!("+{hidden}")),
                )
            })
            .child(icon(icons::CHEVRON_DOWN, 13., c(ui::muted())))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &gpui::MouseDownEvent, window, cx| {
                    this.open_workspace_context_menu(id, ev.position, window, cx);
                }),
            )
            .on_click(cx.listener(|this, _, window, cx| this.toggle_workspace_menu(window, cx)))
    }

    /// Workspace menu contents: open workspaces, a new one, and saved workspaces.
    pub(super) fn render_switcher(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.workspaces.iter().enumerate().map(|(i, ws)| {
            let active = i == self.active;
            let color = self.ws_color(ws.rec.id);
            let ports = self.ws_ports(ws).0.len();
            let id = ws.rec.id;
            let row = div()
                .id(("ws", id as u64))
                .flex()
                .items_center()
                .gap(px(10.))
                .w_full()
                .min_h(px(40.))
                .px(px(10.))
                .rounded(px(8.))
                .cursor_pointer()
                .when(active, |d| d.bg(c(color).opacity(0.18)))
                .hover(|s| s.bg(theme::glass(0.06)))
                .child(self.workspace_marker(&ws.rec, 10.))
                .child(div().flex_1().truncate().child(ws.rec.name.clone()))
                .children(self.ws_attention(ws))
                .when(ports > 0, |d| {
                    d.child(kbd(format!(
                        "{ports} {}",
                        if ports == 1 { "port" } else { "ports" }
                    )))
                })
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &gpui::MouseDownEvent, window, cx| {
                        this.open_workspace_context_menu(id, ev.position, window, cx);
                    }),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.show_workspace_menu = false;
                    this.activate_workspace(i, window, cx)
                }));
            self.reorder_row(
                row,
                reorder::Row::Workspace(id),
                ws.rec.name.clone(),
                reorder::List::Switcher,
                cx,
            )
        });
        let show_closed = self.show_closed;
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(section("Workspaces").py(px(6.)).child(kbd("⌘⌥↑↓")))
            .children(rows)
            .child(
                div()
                    .id("ws-add")
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .min_h(px(36.))
                    .px(px(10.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .text_color(c(ui::text2()))
                    .hover(|s| s.bg(theme::glass(0.06)))
                    .child(icon(icons::PLUS, 12., c(ui::muted())))
                    .child(div().flex_1().child("New workspace"))
                    .child(kbd("⌘N"))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.show_workspace_menu = false;
                        this.new_workspace_dialog(window, cx)
                    })),
            )
            .when(!self.closed.is_empty(), |d| {
                d.child(
                    div()
                        .id("closed-toggle")
                        .mt_1()
                        .px_2()
                        .py_1()
                        .cursor_pointer()
                        .text_size(px(11.))
                        .text_color(c(ui::muted()))
                        .hover(|s| s.text_color(c(ui::text())))
                        .child(format!(
                            "{} Saved ({})",
                            if show_closed { "▾" } else { "▸" },
                            self.closed.len()
                        ))
                        .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                            this.show_closed = !this.show_closed;
                            cx.notify();
                        })),
                )
                .when(show_closed, |d| {
                    d.children(self.closed.iter().map(|w| {
                        let id = w.id;
                        div()
                            .id(("closed-ws", id as u64))
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .min_h(px(34.))
                            .px(px(10.))
                            .rounded(px(8.))
                            .cursor_pointer()
                            .text_color(c(ui::text2()))
                            .hover(|s| s.bg(theme::glass(0.06)).text_color(c(ui::text())))
                            .child(self.workspace_marker(w, 10.))
                            .child(div().flex_1().truncate().child(w.name.clone()))
                            .child(kbd("reopen"))
                            .child(
                                div()
                                    .id(("delete-saved-workspace", id as u64))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(4.))
                                    .h(px(26.))
                                    .px_2()
                                    .rounded(px(7.))
                                    .cursor_pointer()
                                    .text_size(px(11.))
                                    .text_color(c(ui::red()))
                                    .hover(|s| s.bg(c(ui::red()).opacity(0.14)))
                                    .child(icon(icons::TRASH, 13., c(ui::red())))
                                    .child("Delete")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.delete_closed_workspace(id, window, cx)
                                    })),
                            )
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.show_workspace_menu = false;
                                this.reopen_workspace(id, window, cx)
                            }))
                    }))
                })
            })
    }
}
