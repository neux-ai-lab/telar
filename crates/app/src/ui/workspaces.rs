//! Workspaces presentation; no process or persistence I/O.
use super::*;

impl Telar {
    pub(super) fn render_switcher(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let chips = self.workspaces.iter().enumerate().map(|(i, ws)| {
            let active = i == self.active;
            let (running, waiting, done) = self.ws_attention(ws);
            div()
                .id(("ws", ws.rec.id as u64))
                .flex()
                .items_center()
                .gap_2()
                .w_full()
                .px_2()
                .py_2()
                .rounded_md()
                .cursor_pointer()
                .when(active, |d| d.bg(theme::glass(0.06)))
                .hover(|s| s.bg(theme::glass(0.08)))
                .child(dot(c(ws.accent())))
                .child(div().flex_1().truncate().child(ws.rec.name.clone()))
                .when(running > 0, |d| d.child(dot(c(theme::p().blue))))
                .when(waiting > 0, |d| d.child(dot(c(theme::p().yellow))))
                .when(done > 0, |d| d.child(dot(c(theme::p().green))))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.activate_workspace(i, window, cx)
                }))
        });
        div()
            .flex()
            .flex_col()
            .gap_1p5()
            .px_3()
            .pb_2()
            .child(caption("WORKSPACES"))
            .child(
                div().flex().flex_col().gap_1p5().children(chips).child(
                    div()
                        .id("ws-add")
                        .size(px(30.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_md()
                        .cursor_pointer()
                        .border_1()
                        .border_dashed()
                        .border_color(theme::glass(0.12))
                        .hover(|s| s.border_color(c(theme::p().blue)))
                        .child(ico(icon::PLUS, theme::p().overlay0).text_xs())
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.new_workspace_dialog(window, cx)
                        })),
                ),
            )
            .when(!self.closed.is_empty(), |d| {
                let show = self.show_closed;
                d.child(
                    div()
                        .id("closed-toggle")
                        .cursor_pointer()
                        .text_xs()
                        .text_color(c(theme::p().overlay0))
                        .hover(|s| s.text_color(c(theme::p().text)))
                        .child(format!(
                            "{} Closed ({})",
                            if show { "▾" } else { "▸" },
                            self.closed.len()
                        ))
                        .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                            this.show_closed = !this.show_closed;
                            cx.notify();
                        })),
                )
                .when(show, |d| {
                    d.children(self.closed.iter().map(|w| {
                        let id = w.id;
                        div()
                            .id(("closed-ws", id as u64))
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_2()
                            .py(px(3.))
                            .rounded_md()
                            .cursor_pointer()
                            .text_sm()
                            .text_color(c(theme::p().subtext0))
                            .hover(|s| s.bg(theme::glass(0.06)).text_color(c(theme::p().text)))
                            .child(dot(c(
                                theme::p().accents[(id as usize) % theme::p().accents.len()]
                            )))
                            .child(div().flex_1().truncate().child(w.name.clone()))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(c(theme::p().overlay0))
                                    .child("reopen"),
                            )
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.reopen_workspace(id, window, cx)
                            }))
                    }))
                })
            })
    }

    pub(super) fn render_ws_header(
        &self,
        ws: &WorkspaceState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let idx = self.active;
        let id = ws.rec.id;
        let name = ws.rec.name.clone();
        let repos = self.ws_repos(ws).len();
        let summary = format!(
            "{} terminal{} · {} repo{}",
            ws.terminals.len(),
            if ws.terminals.len() == 1 { "" } else { "s" },
            repos,
            if repos == 1 { "" } else { "s" }
        );
        div()
            .flex()
            .flex_col()
            .px_3()
            .py_2()
            .border_t_1()
            .border_b_1()
            .border_color(theme::glass(0.08))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(dot(c(ws.accent())))
                    .child(
                        div()
                            .id("ws-name")
                            .flex_1()
                            .truncate()
                            .font_weight(FontWeight::BOLD)
                            .cursor_pointer()
                            .child(name.clone())
                            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                                if ev.click_count() >= 2 {
                                    this.open_modal(
                                        ModalKind::RenameWorkspace(id),
                                        "Rename workspace",
                                        "name",
                                        &name,
                                        window,
                                        cx,
                                    );
                                }
                            })),
                    )
                    .child(
                        icon_button("ws-new-term", icon::TERMINAL, theme::p().overlay0).on_click(
                            cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.new_terminal(None, window, cx)
                            }),
                        ),
                    )
                    .child(
                        icon_button("ws-open-folder", icon::FOLDER, theme::p().overlay0).on_click(
                            cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.open_folder_dialog(window, cx)
                            }),
                        ),
                    )
                    .child(
                        icon_button("ws-close", icon::CLOSE, theme::p().overlay0).on_click(
                            cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.close_workspace(idx, window, cx)
                            }),
                        ),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(c(theme::p().overlay0))
                    .child(summary),
            )
    }
}
