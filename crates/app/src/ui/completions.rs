//! Composer completion menu: grouped rows, an "Actions" section, an optional detail
//! panel and a pointer at the token being completed.
//!
//! The composer sits at the bottom of the window, so the menu opens above it and the
//! pointer is on its bottom edge. Density is "standard" (32px rows); a compact
//! density (24px) can reuse `Metrics`.
use super::*;
use crate::app::completion::{MenuAction, MenuRow};
use gpui::{Bounds, HighlightStyle, PathBuilder, StyledText, canvas, deferred, point, relative};
use telarterm_complete::{Kind, Suggestion, Tone};

/// Row geometry of one menu density.
struct Metrics {
    row: f32,
    icon: f32,
    list_width: f32,
    max_list_height: f32,
}

const STANDARD: Metrics = Metrics {
    row: 32.,
    icon: 18.,
    list_width: 360.,
    max_list_height: 300.,
};
const DETAIL_WIDTH: f32 = 288.;
const POINTER: f32 = 14.;
/// Gap between the menu's pointer and the composer frame.
const LIFT: f32 = 26.;
const EDGE: f32 = 8.;

fn kind_glyph(kind: Kind) -> (&'static str, u32) {
    match kind {
        Kind::Command => ("$", ui::green()),
        Kind::Subcommand => ("›", ui::blue()),
        Kind::Flag => ("-", ui::blue()),
        Kind::Argument => ("•", ui::text2()),
        Kind::File => ("·", ui::text2()),
        Kind::Directory => ("/", ui::orange()),
        Kind::Alias => ("@", ui::purple()),
        Kind::Variable => ("$", ui::purple()),
        Kind::History => ("↺", ui::muted()),
        Kind::Agent => ("✦", ui::purple()),
        Kind::Branch => ("⑂", ui::violet()),
        Kind::Script => ("▸", ui::green()),
        Kind::Host => ("⇄", ui::blue()),
        Kind::Process => ("◉", ui::orange()),
        Kind::Target => ("▸", ui::orange()),
    }
}

fn tone_color(tone: Tone) -> u32 {
    match tone {
        Tone::Neutral => ui::text2(),
        Tone::Good => ui::green(),
        Tone::Warn => ui::orange(),
        Tone::Accent => ui::purple(),
    }
}

/// Matched characters in blue (indices are char positions).
fn label(s: &Suggestion) -> StyledText {
    let text = s.candidate.display.clone();
    let mut highlights = Vec::new();
    for (ci, (bi, ch)) in text.char_indices().enumerate() {
        if s.indices.binary_search(&(ci as u32)).is_ok() {
            highlights.push((
                bi..bi + ch.len_utf8(),
                HighlightStyle {
                    color: Some(c(ui::blue())),
                    font_weight: Some(FontWeight::MEDIUM),
                    ..Default::default()
                },
            ));
        }
    }
    StyledText::new(text).with_highlights(highlights)
}

fn key_hint(key: impl Into<SharedString>) -> Div {
    div()
        .flex_shrink_0()
        .px(px(4.))
        .rounded(px(4.))
        .border_1()
        .border_color(theme::glass(0.14))
        .font_family(theme::mono())
        .text_size(px(10.5))
        .text_color(c(ui::text2()))
        .child(key.into())
}

fn icon_box(glyph: &'static str, color: u32, m: &Metrics) -> Div {
    div()
        .size(px(m.icon))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.))
        .bg(theme::glass(0.05))
        .font_family(theme::mono())
        .text_size(px(11.))
        .text_color(c(color))
        .child(glyph)
}

fn header(title: &str) -> Div {
    div()
        .flex_shrink_0()
        .px(px(8.))
        .pt(px(10.))
        .pb(px(4.))
        .text_size(px(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(c(ui::muted()))
        .child(title.to_uppercase())
}

/// The pointer: a small triangle that continues the menu's surface and border.
fn pointer(down: bool) -> gpui::Canvas<()> {
    canvas(
        |_, _, _| (),
        move |bounds: Bounds<gpui::Pixels>, _, window, _| {
            let (x, y, w, h) = (
                bounds.left(),
                bounds.top(),
                bounds.size.width,
                bounds.size.height,
            );
            let (base, tip) = if down { (y, y + h) } else { (y + h, y) };
            let mut fill = PathBuilder::fill();
            fill.add_polygon(
                &[point(x, base), point(x + w, base), point(x + w / 2., tip)],
                true,
            );
            if let Ok(path) = fill.build() {
                window.paint_path(path, theme::raised_surface(ui::menu()));
            }
            let mut edge = PathBuilder::stroke(px(1.));
            edge.add_polygon(
                &[point(x, base), point(x + w / 2., tip), point(x + w, base)],
                false,
            );
            if let Ok(path) = edge.build() {
                window.paint_path(path, theme::glass(0.14));
            }
        },
    )
    .absolute()
    .w(px(POINTER))
    .h(px(POINTER / 2.))
}

impl Telar {
    fn completion_row(&self, i: usize, s: &Suggestion, cx: &mut Context<Self>) -> AnyElement {
        let m = &STANDARD;
        let selected = i == self.completion.menu.selected;
        let (glyph, color) = kind_glyph(s.candidate.kind);
        div()
            .id(("completion", i as u64))
            .h(px(m.row))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(8.))
            .rounded(px(7.))
            .cursor_pointer()
            .text_color(c(if selected { ui::text() } else { ui::text2() }))
            .when(selected, |d| d.bg(c(ui::blue()).opacity(0.16)))
            .when(!selected, |d| d.hover(|d| d.bg(theme::glass(0.05))))
            .child(icon_box(glyph, color, m))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(theme::mono())
                    .text_size(px(12.5))
                    .child(label(s)),
            )
            .children(s.candidate.tag.clone().map(|tag| {
                div()
                    .flex_shrink_0()
                    .px(px(4.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(c(ui::purple()).opacity(0.35))
                    .text_size(px(10.))
                    .text_color(c(ui::purple()))
                    .child(tag)
            }))
            .children(s.candidate.description.clone().map(|d| {
                div()
                    .flex_shrink_0()
                    .max_w(px(150.))
                    .truncate()
                    .text_size(px(11.))
                    .text_color(c(ui::muted()))
                    .child(d)
            }))
            .when(selected, |d| d.child(key_hint("→")))
            .on_hover(
                cx.listener(move |this, hovered: &bool, _, cx| this.hover_row(i, *hovered, cx)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.completion.menu.selected = i;
                    this.activate(i, window, cx);
                }),
            )
            .into_any_element()
    }

    fn action_row(&self, index: usize, a: &MenuAction, cx: &mut Context<Self>) -> AnyElement {
        let m = &STANDARD;
        let selected = index == self.completion.menu.selected;
        div()
            .id(("completion-action", index as u64))
            .h(px(m.row))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(8.))
            .rounded(px(7.))
            .cursor_pointer()
            .text_color(c(if selected { ui::text() } else { ui::text2() }))
            .when(selected, |d| d.bg(c(ui::blue()).opacity(0.16)))
            .when(!selected, |d| d.hover(|d| d.bg(theme::glass(0.05))))
            .child(icon_box(a.glyph, a.color, m))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.5))
                    .child(a.label.clone()),
            )
            .child(key_hint(a.key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.activate(index, window, cx);
                }),
            )
            .into_any_element()
    }

    /// Details of the selected completion; rows without provider details get a
    /// generic summary.
    fn completion_detail(&self, s: &Suggestion, m: &Metrics, cx: &mut Context<Self>) -> AnyElement {
        let detail = s.candidate.detail.as_deref();
        let title = detail.map_or_else(|| s.candidate.display.clone(), |d| d.title.clone());
        let mut badges: Vec<(String, Tone)> = detail.map(|d| d.badges.clone()).unwrap_or_default();
        if detail.is_none() {
            badges.push((s.group().to_lowercase(), Tone::Neutral));
            badges.push((s.source.to_string(), Tone::Neutral));
        }
        let mut fields: Vec<(Option<String>, String)> =
            detail.map(|d| d.fields.clone()).unwrap_or_default();
        if detail.is_none()
            && let Some(desc) = &s.candidate.description
        {
            fields.push((Some("Description".into()), desc.clone()));
        }
        if let Some((label, lazy)) = detail.and_then(|d| d.lazy.as_ref()) {
            let value = match self.completion.lazy.get(lazy) {
                Some(Some(v)) => v.clone(),
                _ => "…".into(),
            };
            fields.push((Some(label.clone()), value));
        }
        let primary = detail
            .map(|d| d.primary.clone())
            .filter(|p| !p.is_empty())
            .unwrap_or_else(|| if s.candidate.run { "Run" } else { "Complete" }.into());
        let alt = s.candidate.alt.clone();
        let index = self.completion.menu.selected;
        let mut groups: Vec<Div> = Vec::new();
        for (label, value) in fields {
            let continuation = label.is_none();
            let value_el = div()
                .text_size(px(12.))
                .text_color(c(if continuation {
                    ui::muted()
                } else {
                    ui::text2()
                }))
                .child(value);
            match label {
                Some(label) => groups.push(
                    div()
                        .flex()
                        .flex_col()
                        .flex_shrink_0()
                        .gap(px(2.))
                        .child(
                            div()
                                .font_family(theme::mono())
                                .text_size(px(11.))
                                .text_color(c(ui::muted()))
                                .child(label),
                        )
                        .child(value_el),
                ),
                None => match groups.pop() {
                    Some(g) => groups.push(g.child(value_el)),
                    None => groups.push(div().child(value_el)),
                },
            }
        }
        div()
            .debug_selector(|| "completion-detail".into())
            .w(px(DETAIL_WIDTH))
            .max_h(px(m.max_list_height))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(14.))
            .bg(c(0x000000).opacity(0.12))
            .border_l_1()
            .border_color(theme::glass(0.07))
            .text_size(px(12.))
            .line_height(px(16.))
            .child(
                div()
                    .id(("completion-detail-content", index as u64))
                    .min_h_0()
                    .flex_auto()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .overflow_y_scroll()
                    .child(
                        div()
                            .flex_shrink_0()
                            .truncate()
                            .font_family(theme::mono())
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(c(ui::text()))
                            .child(title),
                    )
                    .when(!badges.is_empty(), |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_shrink_0()
                                .flex_wrap()
                                .gap(px(6.))
                                .children(badges.into_iter().map(|(text, tone)| {
                                    let color = c(tone_color(tone));
                                    div()
                                        .px(px(7.))
                                        .py(px(1.))
                                        .rounded_full()
                                        .bg(color.opacity(0.12))
                                        .text_size(px(11.))
                                        .text_color(color)
                                        .child(text)
                                })),
                        )
                    })
                    .children(groups),
            )
            .child(
                div()
                    .debug_selector(|| "completion-detail-actions".into())
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .gap(px(6.))
                    .child(
                        div()
                            .id("detail-primary")
                            .px(px(10.))
                            .py(px(7.))
                            .rounded(px(7.))
                            .cursor_pointer()
                            .bg(c(ui::blue()))
                            .hover(|d| d.bg(c(ui::blue()).opacity(0.88)))
                            .text_color(c(ui::glass()))
                            .font_weight(FontWeight::MEDIUM)
                            .child(format!("↵ {primary}"))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.activate(index, window, cx);
                                }),
                            ),
                    )
                    .children(alt.map(|alt| {
                        div()
                            .id("detail-secondary")
                            .px(px(10.))
                            .py(px(7.))
                            .rounded(px(7.))
                            .cursor_pointer()
                            .border_1()
                            .border_color(theme::glass(0.10))
                            .hover(|d| d.bg(theme::glass(0.05)))
                            .text_color(c(ui::text2()))
                            .child(format!("⌥↵ {}", alt.label))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.perform(alt.action.clone(), window, cx);
                                }),
                            )
                    })),
            )
            .into_any_element()
    }

    fn completion_footer(
        &self,
        loading: bool,
        has_selection: bool,
        detail: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let hint = |key: &'static str, text: &'static str| {
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .child(key_hint(key))
                .child(text)
        };
        let history = self.completion.menu.history;
        div()
            .flex()
            .items_center()
            .gap(px(14.))
            .px(px(16.))
            .py(px(8.))
            .border_t_1()
            .border_color(theme::glass(0.07))
            .text_size(px(11.))
            .text_color(c(ui::muted()))
            .whitespace_nowrap()
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(14.))
                    .overflow_hidden()
                    .child(hint("↑↓", "navigate"))
                    .when(history, |d| {
                        d.child(hint("⌃R", "next")).child(hint("→", "complete"))
                    })
                    .when(!history, |d| {
                        d.child(hint("→", "complete"))
                            .child(hint("↵", "run"))
                            .when(detail, |d| d.child(hint("⌥↵", "secondary action")))
                    })
                    .when(loading, |d| d.child("loading…"))
                    .child(hint("⌘I", "ask AI")),
            )
            .when(has_selection, |d| {
                d.child(
                    div()
                        .debug_selector(|| "completion-detail-toggle".into())
                        .id("completion-detail-toggle")
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap(px(5.))
                        .px(px(6.))
                        .rounded(px(4.))
                        .cursor_pointer()
                        .text_color(c(ui::blue()))
                        .hover(|s| s.bg(theme::glass(0.08)))
                        .child(key_hint("⌘."))
                        .child(if detail { "Hide details" } else { "Details" })
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.set_detail(!detail, cx);
                            }),
                        ),
                )
            })
    }

    pub(super) fn render_completion_menu(
        &self,
        window: &mut Window,
        context_height: gpui::Pixels,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let m = &STANDARD;
        let state = &self.completion;
        if !state.menu.open {
            return None;
        }
        let response = &state.response;
        let loading = response.pending > 0;
        let input = self.command_input.read(cx);
        let actions = state.actions(input.text());
        let rows = state.rows(&actions);
        let selected = response.items.get(state.menu.selected);
        let detail = state.menu.detail && selected.is_some();
        let width = m.list_width + if detail { DETAIL_WIDTH } else { 0. };

        // Point at the start of the token being completed; slide the menu left
        // when it would leave the window, keeping the pointer on the token.
        let anchor = response
            .items
            .first()
            .map(|s| s.replace.start)
            .unwrap_or_else(|| input.cursor());
        let token_x = input.x_for(anchor).map(f32::from).unwrap_or(0.);
        let (input_left, viewport) = (
            input.bounds().map_or(0., |b| f32::from(b.left())),
            f32::from(window.viewport_size().width),
        );
        let token_abs = input_left + token_x;
        let mut left_abs = token_abs - 18.;
        left_abs = left_abs.min(viewport - width - EDGE).max(EDGE);
        let pointer_x = (token_abs - left_abs - POINTER / 2.).clamp(10., width - POINTER - 10.);

        let items = response.items.len();
        let list_children: Vec<AnyElement> = rows
            .iter()
            .map(|row| match row {
                MenuRow::Header(title) => header(title).into_any_element(),
                MenuRow::Item(i) => self.completion_row(*i, &response.items[*i], cx),
                MenuRow::Action(j) => self.action_row(items + j, &actions[*j], cx),
            })
            .collect();
        let empty = list_children.is_empty();
        let list = div()
            .debug_selector(|| "completion-list".into())
            .id("completion-list")
            .w(px(m.list_width))
            .flex_shrink_0()
            .max_h(px(m.max_list_height))
            .overflow_y_scroll()
            .track_scroll(&state.scroll)
            .flex()
            .flex_col()
            .px(px(8.))
            .pt(px(6.))
            .pb(px(8.))
            .children(list_children)
            .when(empty, |d| {
                d.child(
                    div()
                        .px_2()
                        .h(px(m.row))
                        .flex()
                        .items_center()
                        .text_color(c(ui::muted()))
                        .child(if loading {
                            "Loading…"
                        } else if !state.engine.has_carapace() {
                            "No completions · Carapace not installed"
                        } else {
                            "No completions"
                        }),
                )
            });
        let body = div()
            .flex()
            .flex_col()
            .rounded(px(10.))
            .border_1()
            .border_color(theme::glass(0.14))
            .bg(theme::raised_surface(ui::menu()))
            .shadow(vec![gpui::BoxShadow {
                color: c(0x000000).opacity(0.45),
                offset: point(px(0.), px(18.)),
                blur_radius: px(44.),
                spread_radius: px(0.),
            }])
            .overflow_hidden()
            .child(
                // Keep both columns on the same flex row so the shorter one
                // stretches to the taller one's height (both capped alike).
                div()
                    .flex()
                    .child(list)
                    .when_some(selected.filter(|_| detail), |d, s| {
                        d.child(self.completion_detail(s, m, cx))
                    }),
            )
            .child(self.completion_footer(loading, selected.is_some(), detail, cx));
        Some(
            deferred(
                div()
                    .id("completion-menu")
                    .absolute()
                    .left(px(left_abs - input_left))
                    .bottom(relative(1.))
                    .mb(px(LIFT) + context_height)
                    .w(px(width))
                    .text_size(px(12.))
                    // Dismiss during capture, but still let the clicked control
                    // receive the event (including clicks back in the composer).
                    .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_menu(cx)))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(body)
                    .child(
                        pointer(true)
                            .left(px(pointer_x))
                            .bottom(px(-(POINTER / 2.) + 1.)),
                    ),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::completion::{ComposerMode, MenuState};
    use gpui::{Entity, Focusable, Modifiers, TestAppContext};
    use std::time::Duration;
    use telarterm_complete::{Action, AltAction, Candidate, Detail};

    // Use the real composer and deferred menu with an injected response, no PTY.
    struct ComposerFixture {
        telar: Entity<Telar>,
        workspace: WorkspaceState,
        _subscription: gpui::Subscription,
    }

    impl gpui::Render for ComposerFixture {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            self.telar.update(cx, |telar, cx| {
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .justify_end()
                    .child(telar.render_composer(&self.workspace, window, cx))
            })
        }
    }

    #[gpui::test]
    fn completion_details_follow_keyboard_and_hover(cx: &mut TestAppContext) {
        let dir = tempfile::Builder::new()
            .prefix("telar-")
            .tempdir_in("/tmp")
            .unwrap();
        let mut startup = crate::startup::Startup::prepare(
            &dir.path().join("test.db"),
            &dir.path().join("test.sock"),
        )
        .unwrap();
        startup.store.set("shell_integration", "false").unwrap();
        let workspace = WorkspaceState {
            rec: startup.records.pop().unwrap(),
            terminals: vec![1],
            panes: vec![1],
            focused_pane: 0,
            loaded: true,
        };
        let executor = cx.background_executor.clone();
        let (fixture, cx) = cx.add_window_view(|window, cx| {
            let telar = cx.new(|cx| {
                let mut telar =
                    Telar::new(telarterm_config::Config::default(), startup, window, cx);
                telar.completion.menu = MenuState::opened();
                telar.completion.response.items = ["feat/one", "feat/two"]
                    .into_iter()
                    .map(|name| {
                        let mut candidate = Candidate::new(name, Kind::Branch);
                        candidate.detail = Some(std::sync::Arc::new(Detail {
                            title: name.into(),
                            badges: vec![
                                ("↑2 to push".into(), Tone::Good),
                                ("local".into(), Tone::Neutral),
                            ],
                            fields: vec![
                                (Some("Last commit".into()), "Update composer".into()),
                                (None, "abc123 · 1 day ago · Pat".into()),
                                (Some("Changes vs main".into()), "+2 −1 · 1 file".into()),
                            ],
                            primary: "Checkout here".into(),
                            ..Default::default()
                        }));
                        candidate.alt = Some(AltAction::new(
                            "Open as worktree",
                            Action::OpenWorktree {
                                repo: dir.path().to_path_buf(),
                                branch: name.into(),
                            },
                        ));
                        Suggestion {
                            candidate,
                            source: "git",
                            replace: 0..0,
                            score: 0,
                            indices: vec![],
                        }
                    })
                    .collect();
                window.focus(&telar.command_input.focus_handle(cx));
                telar
            });
            ComposerFixture {
                _subscription: cx.observe(&telar, |_, _, cx| cx.notify()),
                telar,
                workspace,
            }
        });
        cx.simulate_resize(gpui::size(px(960.), px(560.)));
        cx.run_until_parked();
        let menu_state = |cx: &mut gpui::VisualTestContext| {
            cx.update(|_, cx| {
                let menu = &fixture.read(cx).telar.read(cx).completion.menu;
                (menu.open, menu.detail, menu.selected)
            })
        };
        assert_eq!(menu_state(cx), (true, true, 0));
        let detail = cx.debug_bounds("completion-detail").unwrap();
        let list = cx.debug_bounds("completion-list").unwrap();
        assert_eq!(detail.left(), list.right());
        assert_eq!(detail.size.width, px(DETAIL_WIDTH));
        assert_eq!(detail.top(), list.top());
        assert_eq!(detail.bottom(), list.bottom());
        assert!(detail.size.height > px(0.));
        assert!(detail.top() >= px(0.) && detail.right() <= px(960.));
        let actions = cx.debug_bounds("completion-detail-actions").unwrap();
        assert_eq!(detail.bottom() - actions.bottom(), px(14.));

        cx.simulate_keystrokes("left");
        assert_eq!(menu_state(cx), (true, false, 0));
        cx.simulate_keystrokes("cmd-.");
        assert_eq!(menu_state(cx), (true, true, 0));
        cx.simulate_keystrokes("cmd-.");
        assert_eq!(menu_state(cx), (true, false, 0));
        cx.simulate_keystrokes("cmd-.");
        assert_eq!(menu_state(cx), (true, true, 0));
        cx.simulate_keystrokes("escape");
        assert_eq!(menu_state(cx), (true, false, 0));

        let rows = cx.update(|_, cx| {
            let menu = &fixture.read(cx).telar.read(cx).completion;
            assert!(menu.menu.open);
            [1, 2].map(|index| {
                menu.scroll.bounds_for_item(index).unwrap().center() + menu.scroll.offset()
            })
        });
        // Enter the next row before the previous row's dwell has elapsed.
        for position in rows {
            cx.simulate_mouse_move(position, None, Modifiers::none());
        }
        executor.advance_clock(Duration::from_millis(499));
        assert_eq!(menu_state(cx), (true, false, 0));
        executor.advance_clock(Duration::from_millis(1));
        cx.run_until_parked();
        assert_eq!(menu_state(cx), (true, true, 1));

        let detail = cx.debug_bounds("completion-detail").unwrap();
        cx.simulate_click(detail.origin + point(px(5.), px(5.)), Modifiers::none());
        assert_eq!(menu_state(cx), (true, true, 1));
        cx.simulate_click(point(px(10.), px(10.)), Modifiers::none());
        assert_eq!(menu_state(cx), (false, false, 0));

        // Explicitly opening choices keeps the same draft, even for a sole branch.
        let draft = "git checkout feat/o";
        let telar = cx.update(|window, cx| {
            let telar = fixture.read(cx).telar.clone();
            telar.update(cx, |telar, cx| {
                let items = &mut telar.completion.response.items;
                items.truncate(1);
                items[0].replace = "git checkout ".len()..draft.len();
                telar
                    .command_input
                    .update(cx, |input, cx| input.set_text(draft, cx));
                window.focus(&telar.command_input.focus_handle(cx));
            });
            telar
        });
        cx.simulate_keystrokes("tab");
        assert_eq!(menu_state(cx), (true, true, 0));
        cx.update(|_, cx| assert_eq!(telar.read(cx).command_input.read(cx).text(), draft));

        let toggle = cx.debug_bounds("completion-detail-toggle").unwrap();
        cx.simulate_click(toggle.center(), Modifiers::none());
        assert_eq!(menu_state(cx), (true, false, 0));
        let toggle = cx.debug_bounds("completion-detail-toggle").unwrap();
        cx.simulate_click(toggle.center(), Modifiers::none());
        assert_eq!(menu_state(cx), (true, true, 0));
        cx.simulate_keystrokes("tab");
        assert_eq!(menu_state(cx), (true, true, 0));
        cx.simulate_keystrokes("right");
        assert_eq!(menu_state(cx), (false, false, 0));
        cx.update(|_, cx| {
            assert_eq!(
                telar.read(cx).command_input.read(cx).text(),
                "git checkout feat/one "
            );
        });

        let mode_toggle = cx.debug_bounds("composer-mode-toggle").unwrap();
        cx.simulate_click(mode_toggle.center(), Modifiers::none());
        cx.update(|window, cx| {
            let telar = telar.read(cx);
            let input = telar.command_input.read(cx);
            assert_eq!(telar.completion.mode, ComposerMode::Ai);
            assert!(input.is_focused(window));
            assert_eq!(input.text(), "git checkout feat/one ");
        });
        cx.simulate_keystrokes("cmd-i");
        cx.update(|_, cx| assert_eq!(telar.read(cx).completion.mode, ComposerMode::Command));
    }
}
