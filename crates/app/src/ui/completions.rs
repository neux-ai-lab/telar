//! Composer completion menu, anchored above the token being completed.
use super::*;
use gpui::{HighlightStyle, StyledText, relative};
use telarterm_complete::{Kind, Suggestion};

const MENU_WIDTH: f32 = 520.;
const ROW_HEIGHT: f32 = 26.;
const VISIBLE_ROWS: f32 = 10.;
/// Horizontal padding between the composer frame and its text input.
const INPUT_INSET: f32 = 12.;

fn kind_glyph(kind: Kind) -> (&'static str, u32) {
    match kind {
        Kind::Command => ("$", ui::GREEN),
        Kind::Subcommand => ("›", ui::BLUE),
        Kind::Flag => ("-", ui::BLUE),
        Kind::Argument => ("•", ui::TEXT2),
        Kind::File => ("·", ui::TEXT2),
        Kind::Directory => ("/", ui::ORANGE),
        Kind::Alias => ("@", ui::PURPLE),
        Kind::Variable => ("$", ui::PURPLE),
        Kind::History => ("↺", ui::MUTED),
        Kind::Agent => ("✦", ui::PURPLE),
    }
}

/// Matched characters in bold blue (indices are char positions).
fn label(s: &Suggestion) -> StyledText {
    let text = s.candidate.display.clone();
    let mut highlights = Vec::new();
    for (ci, (bi, ch)) in text.char_indices().enumerate() {
        if s.indices.binary_search(&(ci as u32)).is_ok() {
            highlights.push((
                bi..bi + ch.len_utf8(),
                HighlightStyle {
                    color: Some(c(ui::BLUE)),
                    font_weight: Some(FontWeight::BOLD),
                    ..Default::default()
                },
            ));
        }
    }
    StyledText::new(text).with_highlights(highlights)
}

impl Telar {
    pub(super) fn render_completion_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let state = &self.completion;
        if !state.menu.open {
            return None;
        }
        let response = &state.response;
        let loading = response.pending > 0;
        let input = self.command_input.read(cx);
        let anchor = response
            .items
            .first()
            .map(|s| s.replace.start)
            .unwrap_or_else(|| input.cursor());
        let x = input.x_for(anchor).map(f32::from).unwrap_or(0.) + INPUT_INSET;
        let rows = response.items.iter().enumerate().map(|(i, s)| {
            let selected = i == state.menu.selected;
            let (glyph, color) = kind_glyph(s.candidate.kind);
            div()
                .id(("completion", i as u64))
                .h(px(ROW_HEIGHT))
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap_2()
                .px_2()
                .rounded(px(6.))
                .cursor_pointer()
                .when(selected, |d| d.bg(theme::glass(0.10)))
                .hover(|d| d.bg(theme::glass(0.06)))
                .child(
                    div()
                        .w(px(14.))
                        .flex_shrink_0()
                        .text_color(c(color))
                        .child(glyph),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .max_w(px(260.))
                        .truncate()
                        .text_color(c(ui::TEXT))
                        .child(label(s)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(c(ui::MUTED))
                        .text_size(px(11.))
                        .children(s.candidate.description.clone()),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(10.))
                        .text_color(c(ui::FAINT))
                        .child(s.source),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.accept(i, cx);
                    }),
                )
        });
        let footer = div()
            .flex()
            .items_center()
            .gap_3()
            .px_2()
            .pt(px(6.))
            .mt(px(4.))
            .border_t_1()
            .border_color(theme::glass(0.08))
            .text_size(px(10.))
            .text_color(c(ui::FAINT))
            .child(if state.menu.history {
                "history · ⌃R next"
            } else {
                "↑↓ navigate"
            })
            .child("⇥/↵ accept")
            .child("esc close")
            .child(div().flex_1())
            .when(loading, |d| d.child("loading…"))
            .when(!state.engine.has_carapace() && !state.menu.history, |d| {
                d.child("carapace not installed")
            });
        let empty = response.items.is_empty();
        Some(
            div()
                .id("completion-menu")
                .absolute()
                .left(px(x))
                // Sit right above the composer frame (it is at the bottom of the window).
                .bottom(relative(1.))
                .mb(px(6.))
                .w(px(MENU_WIDTH))
                .p(px(6.))
                .flex()
                .flex_col()
                .rounded(px(10.))
                .bg(c(ui::POPOVER).opacity(0.97))
                .border_1()
                .border_color(theme::glass(0.14))
                .shadow_lg()
                .font_family(theme::mono())
                .text_size(px(12.))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .id("completion-list")
                        .max_h(px(ROW_HEIGHT * VISIBLE_ROWS))
                        .overflow_y_scroll()
                        .track_scroll(&state.scroll)
                        .flex()
                        .flex_col()
                        .children(rows)
                        .when(empty, |d| {
                            d.child(
                                div()
                                    .px_2()
                                    .h(px(ROW_HEIGHT))
                                    .flex()
                                    .items_center()
                                    .text_color(c(ui::MUTED))
                                    .child(if loading {
                                        "Loading…"
                                    } else {
                                        "No completions"
                                    }),
                            )
                        }),
                )
                .child(footer)
                .into_any_element(),
        )
    }
}
