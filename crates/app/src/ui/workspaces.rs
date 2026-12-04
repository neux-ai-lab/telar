//! Workspace tabs, grouped selector and the workspace menu; no I/O.
use super::*;

impl Telar {
    /// "All" mode: one colored tab per open workspace.
    pub(super) fn render_ws_tab(
        &self,
        i: usize,
        ws: &WorkspaceState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let on = i == self.active;
        let color = self.ws_color(ws.rec.id);
        let id = ws.rec.id;
        let row = div()
            .id(("ws-tab", id as u64))
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .h(px(30.))
            .px_3()
            .rounded(px(8.))
            .border_1()
            .cursor_pointer()
            .when(on, |d| {
                d.border_color(c(color).opacity(0.45))
                    .bg(c(color).opacity(0.18))
                    .text_color(c(ui::text()))
            })
            .when(!on, |d| {
                d.border_color(gpui::transparent_black())
                    .text_color(c(ui::muted()))
                    .hover(|s| s.bg(theme::glass(0.06)))
            })
            .child(self.workspace_marker(&ws.rec, 10.))
            .child(div().whitespace_nowrap().child(ws.rec.name.clone()))
            .children(self.agent_dots(ws))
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
        let color = self.ws_color(ws.rec.id);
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
            .rounded(px(8.))
            .border_1()
            .border_color(c(color).opacity(0.45))
            .bg(c(color).opacity(0.18))
            .cursor_pointer()
            .hover(|s| s.bg(c(color).opacity(0.24)))
            .child(self.workspace_marker(&ws.rec, 10.))
            .child(
                div()
                    .max_w(px(220.))
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(ws.rec.name.clone()),
            )
            .children(self.agent_dots(ws))
            .when(hidden > 0, |d| {
                d.child(
                    div()
                        .pl_1()
                        .text_size(px(11.))
                        .text_color(c(ui::muted()))
                        .child(format!("+{hidden} hidden")),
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

    /// Workspace menu contents: open workspaces, a new one, and closed ones to reopen.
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
                .children(self.agent_dots(ws))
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
                            "{} Closed ({})",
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
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.show_workspace_menu = false;
                                this.reopen_workspace(id, window, cx)
                            }))
                    }))
                })
            })
    }
}
