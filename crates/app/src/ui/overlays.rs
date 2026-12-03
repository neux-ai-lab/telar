//! Overlays presentation; no process or persistence I/O.
use super::*;

impl Telar {
    pub(super) fn render_modal(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let m = self.modal.as_ref()?;
        Some(
            div()
                .id("modal-backdrop")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_start()
                .justify_center()
                .pt(px(140.))
                .bg(c(theme::p().crust).opacity(0.6))
                .on_click(
                    cx.listener(|this, _: &ClickEvent, window, cx| this.dismiss_modal(window, cx)),
                )
                .child(
                    div()
                        .id("modal")
                        .w(px(440.))
                        .h_auto()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .p_4()
                        .rounded_lg()
                        .bg(theme::surface(theme::p().base))
                        .border_1()
                        .border_color(theme::glass(0.12))
                        .shadow_lg()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(div().font_weight(FontWeight::BOLD).child(m.title.clone()))
                        .child(m.input.clone())
                        .child(
                            div()
                                .text_xs()
                                .text_color(c(theme::p().overlay0))
                                .child("Enter to confirm · Esc to cancel"),
                        ),
                ),
        )
    }
}
