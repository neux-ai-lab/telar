//! Panes presentation; no process or persistence I/O.
use super::*;

impl Telar {
    pub(super) fn render_tabs(
        &self,
        ws: &WorkspaceState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tabs = ws.terminals.iter().map(|id| {
            let id = *id;
            let focused = ws.active_terminal() == Some(id);
            let visible = ws.panes.contains(&id);
            let e = self.terms.get(&id);
            let state = e
                .filter(|e| e.tracker.agent_id.is_some())
                .map(|e| e.tracker.state);
            div()
                .id(("tab", id as u64))
                .group("tab")
                .flex()
                .items_center()
                .gap_1p5()
                .h(px(28.))
                .px_2()
                .rounded_md()
                .max_w(px(240.))
                .cursor_pointer()
                .border_1()
                .border_color(theme::glass(0.08))
                .text_xs()
                .when(focused, |d| {
                    d.bg(c(ws.accent()).opacity(0.08))
                        .text_color(c(theme::p().text))
                        .border_color(c(ws.accent()).opacity(0.30))
                })
                .when(!focused, |d| {
                    d.text_color(c(if visible {
                        theme::p().subtext0
                    } else {
                        theme::p().overlay0
                    }))
                    .hover(|s| s.bg(theme::glass(0.06)))
                })
                .when_some(state, |d, s| d.child(dot(c(state_color(s)))))
                .child(div().truncate().child(self.display_name(id, cx)))
                .when_some(self.terminal_context(id).1, |d, branch| {
                    d.child(
                        div()
                            .max_w(px(110.))
                            .truncate()
                            .font_family(theme::mono())
                            .text_size(px(9.))
                            .text_color(c(theme::p().overlay0))
                            .child(branch),
                    )
                })
                .child(
                    icon_button(("tab-close", id as u64), icon::CLOSE, theme::p().surface2)
                        .invisible()
                        .group_hover("tab", |s| s.visible())
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            this.close_terminal(id, window, cx);
                        })),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.show_terminal(id, window, cx)
                }))
        });
        div()
            .h(px(42.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .bg(theme::surface(theme::p().mantle))
            .border_b_1()
            .border_color(theme::glass(0.08))
            .child(
                div()
                    .id("tabs")
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .px_3()
                    .h_full()
                    .min_w_0()
                    .overflow_x_scroll()
                    .children(tabs),
            )
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .on_mouse_down(MouseButton::Left, |ev, window, _| {
                        if ev.click_count == 2 {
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
                    .px_2()
                    .child(
                        icon_button("tab-new", icon::PLUS, theme::p().subtext0)
                            .text_sm()
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.new_terminal(None, window, cx)
                            })),
                    )
                    .child(
                        icon_button("tab-split", icon::SPLIT, theme::p().subtext0)
                            .text_sm()
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.split_right(window, cx)
                            })),
                    ),
            )
    }

    pub(super) fn render_panes(
        &self,
        ws: &WorkspaceState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        if ws.panes.is_empty() {
            return div()
                .flex_1()
                .bg(theme::surface(theme::p().base))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .text_color(c(theme::p().overlay0))
                .child(ico(icon::TERMINAL, theme::p().surface2).text_3xl())
                .child("No terminals in this workspace")
                .child(
                    div()
                        .id("empty-new")
                        .cursor_pointer()
                        .px_3()
                        .py_1p5()
                        .rounded_md()
                        .bg(theme::glass(0.06))
                        .text_color(c(theme::p().text))
                        .hover(|s| s.bg(theme::glass(0.10)))
                        .child("New terminal  ⌘T")
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.new_terminal(None, window, cx)
                        })),
                );
        }
        let multi = ws.panes.len() > 1;
        let panes = ws.panes.iter().enumerate().filter_map(|(i, id)| {
            let e = self.terms.get(id)?;
            let focused = i == ws.focused_pane;
            let accent = ws.accent();
            Some(
                div()
                    .flex_1()
                    .h_full()
                    .min_w(px(120.))
                    .flex()
                    .flex_col()
                    .when(i > 0, |d| d.border_l_1().border_color(theme::glass(0.08)))
                    .when(multi, |d| {
                        d.child(
                            div()
                                .h(px(24.))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .gap_2()
                                .px_2()
                                .text_xs()
                                .bg(theme::surface(theme::p().mantle))
                                .border_b_1()
                                .border_color(if focused {
                                    c(accent)
                                } else {
                                    theme::glass(0.08)
                                })
                                .text_color(c(if focused {
                                    theme::p().text
                                } else {
                                    theme::p().overlay0
                                }))
                                .child(div().flex_1().truncate().child(self.display_name(*id, cx)))
                                .child(
                                    icon_button(
                                        ("pane-close", i as u64),
                                        icon::CLOSE,
                                        theme::p().overlay0,
                                    )
                                    .on_click(cx.listener(
                                        move |this, _: &ClickEvent, window, cx| {
                                            this.close_pane(i, window, cx)
                                        },
                                    )),
                                ),
                        )
                    })
                    .child(div().flex_1().overflow_hidden().child(e.view.clone())),
            )
        });
        div()
            .flex_1()
            .flex()
            .flex_row()
            .overflow_hidden()
            .children(panes)
    }
}
