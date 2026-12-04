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
                .bg(theme::modal_scrim())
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
                        .gap_3()
                        .p_4()
                        .rounded(px(14.))
                        .bg(theme::raised_surface(ui::popover()))
                        .border_1()
                        .border_color(theme::glass(0.14))
                        .shadow_lg()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .text_size(px(15.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(m.title.clone()),
                        )
                        .child(
                            div()
                                .px_3()
                                .py(px(10.))
                                .rounded(px(10.))
                                .border_1()
                                .border_color(c(ui::blue()).opacity(0.45))
                                .bg(c(0).opacity(0.22))
                                .font_family(theme::mono())
                                .text_size(px(13.))
                                .child(m.input.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(c(ui::muted()))
                                .child("Enter to confirm · Esc to cancel"),
                        ),
                ),
        )
    }
}
