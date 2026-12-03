//! Sidebar presentation; no process or persistence I/O.
use super::*;

impl Telar {
    pub(super) fn render_footer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let hs = self.hooks_status;
        let mark = |ok: bool, name: &str| format!("{}{}", if ok { "✓ " } else { "· " }, name);
        div()
            .flex()
            .flex_col()
            .gap_1()
            .px_3()
            .py_2()
            .border_t_1()
            .border_color(theme::glass(0.08))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_xs()
                    .text_color(c(theme::p().overlay0))
                    .child(ico(
                        icon::HOOK,
                        if hs.all() {
                            theme::p().green
                        } else {
                            theme::p().yellow
                        },
                    ))
                    .child(format!(
                        "{}  {}  {}",
                        mark(hs.claude, "claude"),
                        mark(hs.codex, "codex"),
                        mark(hs.opencode, "opencode")
                    ))
                    .when(!hs.all(), |d| {
                        d.child(div().flex_1()).child(
                            div()
                                .id("install-hooks")
                                .cursor_pointer()
                                .px_1p5()
                                .rounded_sm()
                                .bg(theme::glass(0.06))
                                .text_color(c(theme::p().text))
                                .hover(|s| s.bg(theme::glass(0.10)))
                                .child("Install")
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.install_hooks(window, cx)
                                })),
                        )
                    }),
            )
    }

    pub(super) fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut sidebar = div()
            .w(px(264.))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(theme::glass(0.08));
        if let Some(ws) = self.active_ws() {
            sidebar = sidebar.child(self.render_ws_header(ws, cx)).child(
                div()
                    .id("sidebar-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .child(div().px_3().pt_3().pb_1().child(caption("WORKTREES")))
                    .child(self.render_tree(ws, cx))
                    .child(self.render_ports(ws, cx))
                    .child(self.render_agents(ws, cx))
                    .child(div().flex_1()),
            );
        } else {
            sidebar = sidebar.child(
                div()
                    .flex_1()
                    .p_4()
                    .text_xs()
                    .text_color(c(theme::p().overlay0))
                    .child("Create or reopen a workspace from the top bar."),
            );
        }
        sidebar.child(self.render_footer(cx))
    }
}
