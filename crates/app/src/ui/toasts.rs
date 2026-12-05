//! In-app agent notices, stacked in the bottom-right corner.
use super::*;

impl Telar {
    pub(super) fn render_hook_nudge(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let (terminal, agent) = self.pending_hook_nudge?;
        Some(
            gpui::deferred(
                div().absolute().left(px(12.)).bottom(px(40.)).w(px(300.)).occlude().p(px(12.))
                    .flex().flex_col().gap_2().rounded(px(10.)).border_1().border_color(theme::glass(0.18))
                    .bg(c(ui::glass())).shadow_lg()
                    .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child(format!("Connect {} to Telar", agent.label())))
                    .child(div().text_size(px(12.)).text_color(c(ui::text2())).child("Hooks are not installed. Install them to enable agent session integration."))
                    .child(div().flex().gap_2()
                        .child(div().id("install-agent-hook").px_2().py_1().rounded(px(6.)).cursor_pointer().bg(c(ui::red())).child("Install hooks").on_click(cx.listener(move |this, _, w, cx| this.confirm_agent_hook(agent, false, w, cx))))
                        .child(div().id("dismiss-agent-hook").px_2().py_1().rounded(px(6.)).cursor_pointer().bg(theme::glass(0.10)).child("Dismiss").on_click(cx.listener(move |this, _, _, cx| {
                            this.dismissed_hook_nudges.insert((terminal, agent));
                            this.pending_hook_nudge = None;
                            cx.notify();
                        })))
                    )
            ).with_priority(1)
        )
    }

    pub(super) fn render_toasts(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if self.toasts.is_empty() {
            return None;
        }
        Some(
            gpui::deferred(
                div()
                    .absolute()
                    .right(px(16.))
                    .bottom(px(40.))
                    .w(px(300.))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(self.toasts.iter().map(|toast| {
                        let (id, terminal) = (toast.id, toast.terminal);
                        let tone = c(state_color(toast.state));
                        div()
                            .id(("toast", id))
                            .occlude()
                            .flex()
                            .gap(px(9.))
                            .p(px(10.))
                            .rounded(px(9.))
                            .border_1()
                            .border_color(theme::glass(0.14))
                            // Opaque, like the other popovers: readable over any wallpaper.
                            .bg(c(ui::glass()))
                            .shadow_lg()
                            .cursor_pointer()
                            .child(div().pt(px(4.)).child(glow_dot(tone, 7.)))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(c(ui::text()))
                                            .child(toast.title.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .line_clamp(2)
                                            .text_color(c(ui::text2()))
                                            .child(toast.body.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .id(("toast-close", id))
                                    .flex_shrink_0()
                                    .px(px(4.))
                                    .rounded(px(4.))
                                    .text_size(px(12.))
                                    .text_color(c(ui::muted()))
                                    .hover(|s| s.bg(theme::glass(0.10)))
                                    .child("✕")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.toasts.retain(|t| t.id != id);
                                        cx.notify();
                                    })),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.toasts.retain(|t| t.id != id);
                                this.show_terminal(terminal, window, cx);
                            }))
                    })),
            )
            .with_priority(2),
        )
    }
}
