//! Popover for pasted or dropped files: preview, then ↵ inserts the paths.
use super::*;
use crate::app::attachments::PasteTarget;
use gpui::{ExternalPaths, ObjectFit, StyledImage, img};

/// Files listed before "+N more".
const LISTED: usize = 5;

fn human_size(bytes: u64) -> String {
    match bytes {
        1_000_000_000.. => format!("{:.1} GB", bytes as f64 / 1e9),
        1_000_000.. => format!("{:.1} MB", bytes as f64 / 1e6),
        1000.. => format!("{:.0} KB", bytes as f64 / 1e3),
        _ => format!("{bytes} B"),
    }
}

impl Telar {
    pub(super) fn render_attachments(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let attachments = self.attachments.as_ref()?;
        let items = &attachments.items;
        let first = items.first()?;
        // One image (pasted or a single image file) gets a large preview.
        let preview = match (&attachments.image, items.len(), first.is_image) {
            (Some(image), _, _) => Some(img(image.clone())),
            (None, 1, true) => Some(img(first.path.clone())),
            _ => None,
        };
        let action = match (attachments.target, items.len()) {
            (PasteTarget::Terminal(_), 1) => "Paste path",
            (PasteTarget::Terminal(_), _) => "Paste paths",
            (PasteTarget::Composer, 1) => "Insert path",
            (PasteTarget::Composer, _) => "Insert paths",
        };
        let title = if attachments.image.is_some() {
            "Pasted image".to_string()
        } else if items.len() == 1 {
            "1 file".to_string()
        } else {
            format!("{} files", items.len())
        };
        let card = div()
            .id("attachments")
            .track_focus(&self.attachment_focus)
            .occlude()
            .w(px(360.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(12.))
            .rounded(px(10.))
            .border_1()
            .border_color(theme::glass(0.14))
            // Opaque like the completion menu and hover cards.
            .bg(c(ui::glass()))
            .shadow_lg()
            .text_size(px(12.))
            .text_color(c(ui::text()))
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| {
                match ev.keystroke.key.as_str() {
                    "enter" => this.confirm_attachments(window, cx),
                    "escape" => this.cancel_attachments(window, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .on_mouse_down_out(
                cx.listener(|this, _, window, cx| this.cancel_attachments(window, cx)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(icon(
                        if attachments.image.is_some() {
                            icons::IMAGE
                        } else {
                            icons::FILE
                        },
                        14.,
                        c(ui::muted()),
                    ))
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    ),
            )
            .when_some(preview, |d, preview| {
                d.child(
                    div()
                        .flex()
                        .justify_center()
                        .max_h(px(220.))
                        .rounded(px(7.))
                        .overflow_hidden()
                        .bg(theme::glass(0.06))
                        .child(
                            preview
                                .max_h(px(220.))
                                .max_w_full()
                                .object_fit(ObjectFit::Contain),
                        ),
                )
            })
            .children(items.iter().take(LISTED).map(|item| {
                let name = item
                    .path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| item.path.display().to_string());
                let folder = item
                    .path
                    .parent()
                    .map(|p| tree::tail_path(&p.display().to_string(), 36))
                    .unwrap_or_default();
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(icon(
                        match (item.size.is_some(), item.is_image) {
                            (false, _) => icons::FOLDER,
                            (true, true) => icons::IMAGE,
                            (true, false) => icons::FILE,
                        },
                        13.,
                        c(ui::muted()),
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().truncate().child(name))
                            .child(
                                div()
                                    .truncate()
                                    .font_family(theme::mono())
                                    .text_size(px(10.5))
                                    .text_color(c(ui::muted()))
                                    .child(folder),
                            ),
                    )
                    .children(item.size.map(|size| {
                        div()
                            .flex_shrink_0()
                            .text_size(px(11.))
                            .text_color(c(ui::muted()))
                            .child(human_size(size))
                    }))
            }))
            .when(items.len() > LISTED, |d| {
                d.child(
                    div()
                        .text_size(px(11.))
                        .text_color(c(ui::muted()))
                        .child(format!("+{} more", items.len() - LISTED)),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .pt(px(2.))
                    .child(
                        button("attachments-cancel", "Cancel")
                            .h(px(26.))
                            .child(kbd("Esc"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.cancel_attachments(window, cx)
                            })),
                    )
                    .child(
                        button("attachments-insert", action)
                            .h(px(26.))
                            .text_color(c(ui::text()))
                            .bg(c(ui::blue()).opacity(0.22))
                            .child(kbd("↵"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.confirm_attachments(window, cx)
                            })),
                    ),
            );
        Some(
            gpui::deferred(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_end()
                    .justify_center()
                    .pb(px(96.))
                    .child(card),
            )
            .with_priority(3),
        )
    }
}

/// Makes an element accept files dragged from Finder.
pub(super) fn file_drop_target<E: InteractiveElement + Styled>(
    element: E,
    terminal: Option<i64>,
    cx: &mut Context<Telar>,
) -> E {
    element
        .drag_over::<ExternalPaths>(|style, _, _, _| style.bg(c(ui::blue()).opacity(0.08)))
        .on_drop(cx.listener(move |this, paths: &ExternalPaths, window, cx| {
            this.drop_paths(terminal, paths.paths(), window, cx)
        }))
}
