//! Overlays presentation; no process or persistence I/O.
use super::*;

impl Telar {
    pub(super) fn render_modal(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let m = self.modal.as_ref()?;
        let close_terminal = match &m.kind {
            ModalKind::CloseTerminal(id) => Some(*id),
            _ => None,
        };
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
                        .when(close_terminal.is_some(), |d| {
                            d.child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(c(ui::muted()))
                                    .child("Closing this terminal will stop its running process."),
                            )
                            .child(div().size(px(1.)).opacity(0.).child(m.input.clone()))
                            .child(
                                div()
                                    .flex()
                                    .justify_end()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id("cancel-close-running-terminal")
                                            .px_3()
                                            .py_2()
                                            .rounded(px(8.))
                                            .cursor_pointer()
                                            .bg(c(0).opacity(0.22))
                                            .child("Cancel")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.dismiss_modal(window, cx)
                                            })),
                                    )
                                    .child(
                                        div()
                                            .id("confirm-close-running-terminal")
                                            .px_3()
                                            .py_2()
                                            .rounded(px(8.))
                                            .cursor_pointer()
                                            .bg(c(ui::red()).opacity(0.8))
                                            .child("Terminate & close")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                if let Some(id) = close_terminal {
                                                    this.confirm_close_terminal(id, window, cx);
                                                }
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(c(ui::muted()))
                                    .child("Enter to terminate · Esc to cancel"),
                            )
                        })
                        .when(close_terminal.is_none(), |d| {
                            d.child(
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
                        })
                        .when(close_terminal.is_none(), |d| {
                            d.child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(c(ui::muted()))
                                    .child("Enter to confirm · Esc to cancel"),
                            )
                        }),
                ),
        )
    }
}
