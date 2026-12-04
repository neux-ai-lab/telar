//! Single-line native input; storage and IME/selection rules are a pure model.
mod model;

use crate::theme::{self, c};
use gpui::{
    App, Bounds, ClipboardItem, Context, ElementInputHandler, EntityInputHandler, EventEmitter,
    FocusHandle, Focusable, Hsla, KeyDownEvent, MouseButton, Pixels, Point, ShapedLine,
    SharedString, TextRun, UTF16Selection, UnderlineStyle, Window, canvas, div, fill, point,
    prelude::*, px, size,
};
use model::Editor;
use std::ops::Range;

pub enum InputEvent {
    Submit(String),
    Cancel,
    /// Text or cursor changed (typing, IME, paste, programmatic edits).
    Changed,
    /// ⌘V in an input with rich paste on: the owner reads the clipboard.
    PasteRequest,
}

/// Optional presentation over the text: syntax colors and inline ghost text.
#[derive(Clone, Default, PartialEq)]
pub struct Decorations {
    /// Non-overlapping byte ranges in ascending order.
    pub highlights: Vec<(Range<usize>, Hsla)>,
    /// Shown dimmed after the text while the cursor is at the end.
    pub ghost: Option<SharedString>,
}

pub struct TextInput {
    focus: FocusHandle,
    model: Editor,
    placeholder: SharedString,
    layout: Option<(ShapedLine, Bounds<Pixels>, Pixels)>,
    selecting: bool,
    tab_stop: bool,
    decorations: Decorations,
    rich_paste: bool,
}
impl EventEmitter<InputEvent> for TextInput {}
impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TextInput {
    pub fn new(
        placeholder: impl Into<SharedString>,
        initial: &str,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            focus: cx.focus_handle(),
            model: Editor::new(initial),
            placeholder: placeholder.into(),
            layout: None,
            selecting: false,
            tab_stop: false,
            decorations: Decorations::default(),
            rich_paste: false,
        }
    }
    pub fn with_tab_stop(mut self) -> Self {
        self.focus = self.focus.tab_index(0).tab_stop(true);
        self.tab_stop = true;
        self
    }

    pub fn text(&self) -> &str {
        &self.model.text
    }
    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.model = Editor::new(text);
        self.layout = None;
        self.changed(cx);
    }
    /// Cursor byte offset.
    pub fn cursor(&self) -> usize {
        self.model.cursor
    }
    /// Replaces a byte range and moves the cursor after the inserted text.
    pub fn replace_range(&mut self, range: Range<usize>, text: &str, cx: &mut Context<Self>) {
        self.model.replace_range(range, text);
        self.changed(cx);
    }
    pub fn set_decorations(&mut self, decorations: Decorations, cx: &mut Context<Self>) {
        if self.decorations != decorations {
            self.decorations = decorations;
            cx.notify();
        }
    }
    /// An IME composition is in progress (keys belong to the input method).
    pub fn is_composing(&self) -> bool {
        self.model.marked.is_some()
    }
    pub fn has_ghost(&self) -> bool {
        self.decorations.ghost.is_some()
            && self.model.cursor == self.model.text.len()
            && self.model.selection().is_empty()
            && !self.is_composing()
    }
    /// Horizontal offset of byte `offset` from the input's left edge in the last frame.
    pub fn x_for(&self, offset: usize) -> Option<Pixels> {
        let (line, _, scroll) = self.layout.as_ref()?;
        Some((line.x_for_index(offset.min(self.model.text.len())) - *scroll).max(px(0.)))
    }
    /// Window-space bounds of the text area in the last frame.
    pub fn bounds(&self) -> Option<Bounds<Pixels>> {
        self.layout.as_ref().map(|(_, bounds, _)| *bounds)
    }
    pub fn set_placeholder(
        &mut self,
        placeholder: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        let placeholder = placeholder.into();
        if self.placeholder != placeholder {
            self.placeholder = placeholder;
            cx.notify();
        }
    }
    fn changed(&mut self, cx: &mut Context<Self>) {
        cx.emit(InputEvent::Changed);
        cx.notify();
    }
    pub fn is_focused(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }
    /// Inserts `text` at the cursor (replacing any selection).
    /// Lets the owner handle ⌘V (files, images) through [`InputEvent::PasteRequest`].
    pub fn set_rich_paste(&mut self, on: bool) {
        self.rich_paste = on;
    }

    pub fn insert(&mut self, text: &str, cx: &mut Context<Self>) {
        self.model.replace(None, text, false, None);
        self.changed(cx);
    }
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.set_text("", cx);
    }
    fn index_for_point(&self, position: Point<Pixels>) -> usize {
        self.layout
            .as_ref()
            .map(|(line, bounds, scroll)| {
                line.closest_index_for_x(position.x - bounds.left() + *scroll)
            })
            // Never place the cursor inside the ghost suffix.
            .map_or(0, |i| i.min(self.model.text.len()))
    }
    fn on_key(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        match ks.key.as_str() {
            "enter" if self.model.marked.is_some() => return, // IME commits before submitting.
            "enter" => cx.emit(InputEvent::Submit(self.text().to_string())),
            "escape" if self.model.marked.is_some() => self.model.replace(None, "", false, None),
            "escape" => cx.emit(InputEvent::Cancel),
            "left" | "right" if ks.modifiers.platform => self.model.move_to(
                if ks.key == "left" {
                    0
                } else {
                    self.text().len()
                },
                ks.modifiers.shift,
            ),
            "left" | "right" => self.model.horizontal(ks.key == "right", ks.modifiers.shift),
            "home" | "end" => self.model.move_to(
                if ks.key == "home" {
                    0
                } else {
                    self.text().len()
                },
                ks.modifiers.shift,
            ),
            "backspace" if ks.modifiers.platform => {
                self.model.move_to(0, true);
                self.model.delete(false);
            }
            "backspace" => self.model.delete(false),
            "delete" => self.model.delete(true),
            "a" if ks.modifiers.platform => self.model.select_all(),
            "c" | "x" if ks.modifiers.platform => {
                let selection = self.model.selection();
                if !selection.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(self.text()[selection].into()));
                    if ks.key == "x" {
                        self.model.replace(None, "", false, None);
                    }
                }
            }
            "v" if ks.modifiers.platform && self.rich_paste => {
                cx.stop_propagation();
                cx.emit(InputEvent::PasteRequest);
                return;
            }
            "v" if ks.modifiers.platform => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.model.replace(None, &text, false, None);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        self.changed(cx);
    }
}

impl Render for TextInput {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let input = cx.entity();
        let paint_input = input.clone();
        div()
            .id("text-input")
            .track_focus(&self.focus)
            .when(self.tab_stop, |input| {
                input.focus(|s| s.bg(theme::glass(0.08)))
            })
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                    window.focus(&this.focus);
                    this.model
                        .move_to(this.index_for_point(event.position), event.modifiers.shift);
                    if event.click_count >= 2 {
                        this.model.select_all();
                    }
                    this.selecting = true;
                    cx.stop_propagation();
                    this.changed(cx);
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, _, cx| {
                if this.selecting && event.pressed_button == Some(MouseButton::Left) {
                    this.model
                        .move_to(this.index_for_point(event.position), true);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.selecting = false),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.selecting = false),
            )
            // Frame, font and size come from the container (composer, palette, modal).
            .w_full()
            .overflow_hidden()
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let this = input.read(cx);
                        let style = window.text_style();
                        let empty = this.text().is_empty();
                        let ghost = this.decorations.ghost.as_ref().filter(|_| {
                            this.has_ghost()
                                && this.model.marked.is_none()
                                && this.focus.is_focused(window)
                        });
                        let text: SharedString = match ghost {
                            Some(ghost) => format!("{}{ghost}", this.text()).into(),
                            None if empty => this.placeholder.clone(),
                            None => this.text().to_string().into(),
                        };
                        let text_len = if empty && ghost.is_none() {
                            0
                        } else {
                            this.text().len()
                        };
                        let run = TextRun {
                            len: text.len(),
                            font: style.font(),
                            color: c(if empty {
                                theme::p().overlay0
                            } else {
                                theme::p().text
                            }),
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        };
                        let runs = match &this.model.marked {
                            None if !empty || ghost.is_some() => decorated_runs(
                                &run,
                                text_len,
                                text.len(),
                                &this.decorations.highlights,
                            ),
                            Some(mark) => vec![
                                TextRun {
                                    len: mark.start,
                                    ..run.clone()
                                },
                                TextRun {
                                    len: mark.len(),
                                    underline: Some(UnderlineStyle {
                                        thickness: px(1.),
                                        color: Some(run.color),
                                        wavy: false,
                                    }),
                                    ..run.clone()
                                },
                                TextRun {
                                    len: text.len() - mark.end,
                                    ..run
                                },
                            ]
                            .into_iter()
                            .filter(|run| run.len > 0)
                            .collect(),
                            None => vec![run],
                        };
                        let line = window.text_system().shape_line(
                            text,
                            style.font_size.to_pixels(window.rem_size()),
                            &runs,
                            None,
                        );
                        let scroll = (line.x_for_index(this.model.cursor) - bounds.size.width
                            + px(4.))
                        .max(px(0.));
                        (line, scroll)
                    },
                    move |bounds, (line, scroll), window, cx| {
                        let this = paint_input.read(cx);
                        let selection = this.model.selection();
                        let focused = this.focus.is_focused(window);
                        let focus = this.focus.clone();
                        let cursor = this.model.cursor;
                        let origin = point(bounds.left() - scroll, bounds.top());
                        if focused && !selection.is_empty() {
                            let start = line.x_for_index(selection.start);
                            let end = line.x_for_index(selection.end);
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(origin.x + start, origin.y),
                                    size(end - start, bounds.size.height),
                                ),
                                theme::glass(0.18),
                            ));
                        }
                        let _ = line.paint(origin, bounds.size.height, window, cx);
                        if focused && selection.is_empty() {
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(origin.x + line.x_for_index(cursor), origin.y),
                                    size(px(2.), bounds.size.height),
                                ),
                                c(theme::p().blue),
                            ));
                        }
                        window.handle_input(
                            &focus,
                            ElementInputHandler::new(bounds, paint_input.clone()),
                            cx,
                        );
                        paint_input
                            .update(cx, |this, _| this.layout = Some((line, bounds, scroll)));
                    },
                )
                .h(px(20.))
                .w_full(),
            )
    }
}

/// Default-colored runs with syntax colors over `0..text_len` and a dim ghost suffix.
fn decorated_runs(
    base: &TextRun,
    text_len: usize,
    total: usize,
    highlights: &[(Range<usize>, Hsla)],
) -> Vec<TextRun> {
    let mut runs = Vec::new();
    let mut at = 0;
    for (range, color) in highlights {
        let (start, end) = (range.start.max(at), range.end.min(text_len));
        if start >= end {
            continue;
        }
        if start > at {
            runs.push(TextRun {
                len: start - at,
                ..base.clone()
            });
        }
        runs.push(TextRun {
            len: end - start,
            color: *color,
            ..base.clone()
        });
        at = end;
    }
    if text_len > at {
        runs.push(TextRun {
            len: text_len - at,
            ..base.clone()
        });
    }
    if total > text_len {
        runs.push(TextRun {
            len: total - text_len,
            color: theme::composer_ghost(),
            ..base.clone()
        });
    }
    runs
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let bytes = self.model.range_from_utf16(range);
        *actual = Some(self.model.utf16(bytes.start)..self.model.utf16(bytes.end));
        Some(self.text()[bytes].into())
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let selection = self.model.selection();
        Some(UTF16Selection {
            range: self.model.utf16(selection.start)..self.model.utf16(selection.end),
            reversed: self.model.cursor < self.model.anchor,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.model
            .marked
            .as_ref()
            .map(|r| self.model.utf16(r.start)..self.model.utf16(r.end))
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.model.marked = None;
        self.changed(cx);
    }
    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.model.replace(range, text, false, None);
        self.changed(cx);
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.model.replace(range, text, true, selected);
        self.changed(cx);
    }
    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let (line, bounds, scroll) = self.layout.as_ref()?;
        let bytes = self.model.range_from_utf16(range);
        Some(Bounds::new(
            point(
                bounds.left() - *scroll + line.x_for_index(bytes.start),
                bounds.top(),
            ),
            size(
                line.x_for_index(bytes.end) - line.x_for_index(bytes.start),
                bounds.size.height,
            ),
        ))
    }
    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.model.utf16(self.index_for_point(position)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    #[gpui::test(iterations = 4)]
    fn native_input_selection_and_composition(cx: &mut TestAppContext) {
        let (input, cx) = cx.add_window_view(|window, cx| {
            let input = TextInput::new("Command", "A🙂Z", cx);
            window.focus(&input.focus);
            input
        });
        cx.update(|window, cx| {
            input.update(cx, |input, cx| {
                input.replace_and_mark_text_in_range(Some(1..3), "日本", Some(1..2), window, cx);
                assert_eq!(input.marked_text_range(window, cx), Some(1..3));
                assert_eq!(
                    input.selected_text_range(false, window, cx).unwrap().range,
                    2..3
                );
                input.replace_text_in_range(None, "語", window, cx);
                assert_eq!(input.text(), "A語Z");
                let mut adjusted = None;
                assert_eq!(
                    input
                        .text_for_range(1..2, &mut adjusted, window, cx)
                        .as_deref(),
                    Some("語")
                );
                input.clear(cx);
                assert!(input.model.marked.is_none());
            })
        });
        cx.simulate_keystrokes("cmd-a");
        cx.simulate_input("hello");
        cx.simulate_keystrokes("left backspace");
        cx.update(|_, cx| assert_eq!(input.read(cx).text(), "helo"));
    }

    #[gpui::test]
    fn completion_hooks_emit_changes_and_replace_tokens(cx: &mut TestAppContext) {
        let (input, cx) = cx.add_window_view(|window, cx| {
            let input = TextInput::new("Command", "", cx);
            window.focus(&input.focus);
            input
        });
        let changes = std::rc::Rc::new(std::cell::Cell::new(0));
        cx.update(|_, cx| {
            let changes = changes.clone();
            cx.subscribe(&input, move |_, ev: &InputEvent, _| {
                if matches!(ev, InputEvent::Changed) {
                    changes.set(changes.get() + 1);
                }
            })
            .detach();
        });
        cx.simulate_input("git ch");
        assert!(changes.get() >= 1, "typing emits Changed");
        cx.update(|window, cx| {
            input.update(cx, |input, cx| {
                assert_eq!(input.cursor(), 6);
                input.set_decorations(
                    Decorations {
                        highlights: vec![(0..3, c(theme::ui::green()))],
                        ghost: Some("eckout".into()),
                    },
                    cx,
                );
                assert!(input.has_ghost());
                input.replace_range(4..6, "checkout ", cx);
                assert_eq!(input.text(), "git checkout ");
                assert_eq!(input.cursor(), 13);
                assert!(input.focus.is_focused(window));
            })
        });
        // Paints without panicking with highlights and ghost runs.
        cx.run_until_parked();
    }

    #[test]
    fn decorated_runs_cover_text_and_ghost() {
        let base = TextRun {
            len: 0,
            font: gpui::font("Menlo"),
            color: c(theme::ui::text()),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = decorated_runs(
            &base,
            10,
            14,
            &[(0..3, c(theme::ui::green())), (5..20, c(theme::ui::blue()))],
        );
        assert_eq!(runs.iter().map(|r| r.len).sum::<usize>(), 14);
        assert_eq!(runs.iter().map(|r| r.len).collect::<Vec<_>>(), [3, 2, 5, 4]);
        assert_eq!(runs[3].color, theme::composer_ghost());
    }
}
