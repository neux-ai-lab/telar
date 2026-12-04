//! Overlays presentation; no process or persistence I/O.
use super::*;

/// Text and buttons of a modal that asks a question instead of taking input.
struct Confirm {
    body: String,
    secondary: &'static str,
    primary: &'static str,
    /// The primary action stops processes.
    destructive: bool,
    hint: &'static str,
}

impl Telar {
    fn confirm_of(&self, kind: &ModalKind) -> Option<Confirm> {
        Some(match kind {
            ModalKind::CloseTerminal(_) => Confirm {
                body: "Closing this terminal will stop its running process.".into(),
                secondary: "Cancel",
                primary: "Terminate & close",
                destructive: true,
                hint: "Enter to terminate · Esc to cancel",
            },
            ModalKind::QuitApp => Confirm {
                body: "Quitting Telar will terminate these processes.".into(),
                secondary: "Cancel",
                primary: "Terminate & quit",
                destructive: true,
                hint: "Enter to quit · Esc to cancel",
            },
            ModalKind::AgentClash { names, mover, .. } => {
                let later = self
                    .terms
                    .get(mover)
                    .and_then(|e| e.agent_name(&self.registry))
                    .unwrap_or("the later agent");
                Confirm {
                    body: format!(
                        "{} are working in the same checkout and may overwrite each other's \
                         changes. Keep working here, or move {later} to a new worktree.",
                        worktrees::join_names(names)
                    ),
                    secondary: "Keep working",
                    primary: "Move to worktree",
                    destructive: false,
                    hint: "Enter to move · Esc to keep working",
                }
            }
            _ => return None,
        })
    }

    pub(super) fn render_modal(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let m = self.modal.as_ref()?;
        let confirm = self.confirm_of(&m.kind);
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
                        .when_some(confirm, |d, confirm| {
                            let primary_bg = if confirm.destructive {
                                c(ui::red()).opacity(0.8)
                            } else {
                                c(ui::blue()).opacity(0.8)
                            };
                            d.child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(c(ui::muted()))
                                    .child(confirm.body),
                            )
                            // Hidden input: keeps focus for Enter / Esc.
                            .child(div().size(px(1.)).opacity(0.).child(m.input.clone()))
                            .child(
                                div()
                                    .flex()
                                    .justify_end()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id("modal-secondary")
                                            .px_3()
                                            .py_2()
                                            .rounded(px(8.))
                                            .cursor_pointer()
                                            .bg(c(0).opacity(0.22))
                                            .child(confirm.secondary)
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.modal_choice(false, window, cx)
                                            })),
                                    )
                                    .child(
                                        div()
                                            .id("modal-primary")
                                            .px_3()
                                            .py_2()
                                            .rounded(px(8.))
                                            .cursor_pointer()
                                            .bg(primary_bg)
                                            .child(confirm.primary)
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.modal_choice(true, window, cx)
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(c(ui::muted()))
                                    .child(confirm.hint),
                            )
                        })
                        .when(self.confirm_of(&m.kind).is_none(), |d| {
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
                            .child(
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
