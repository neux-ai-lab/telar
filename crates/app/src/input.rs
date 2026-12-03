//! Minimal single-line text input (IME-aware, so accents work).

use std::ops::Range;

use gpui::{
    App, Bounds, Context, ElementInputHandler, EntityInputHandler, EventEmitter, FocusHandle,
    Focusable, KeyDownEvent, MouseButton, Pixels, Point, SharedString, UTF16Selection, Window,
    canvas, div, prelude::*, px,
};

use crate::theme::{self, c};

pub enum InputEvent {
    Submit(String),
    Cancel,
}

pub struct TextInput {
    focus: FocusHandle,
    pub text: String,
    marked: Option<String>,
    placeholder: SharedString,
}

impl EventEmitter<InputEvent> for TextInput {}

impl Focusable for TextInput {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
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
            text: initial.into(),
            marked: None,
            placeholder: placeholder.into(),
        }
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.text.clear();
        self.marked = None;
        cx.notify();
    }

    fn on_key(&mut self, ev: &KeyDownEvent, _w: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        match ks.key.as_str() {
            "enter" => cx.emit(InputEvent::Submit(self.text.trim().to_string())),
            "escape" => cx.emit(InputEvent::Cancel),
            "backspace" => {
                if ks.modifiers.platform || ks.modifiers.alt {
                    self.text.clear();
                } else {
                    self.text.pop();
                }
                cx.notify();
            }
            "v" if ks.modifiers.platform => {
                if let Some(t) = cx.read_from_clipboard().and_then(|i| i.text()) {
                    self.text.push_str(&single_line(&t));
                    cx.notify();
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }
}

impl Render for TextInput {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let focus = self.focus.clone();
        let empty = self.text.is_empty() && self.marked.is_none();
        let shown = if empty {
            self.placeholder.to_string()
        } else {
            format!("{}{}", self.text, self.marked.clone().unwrap_or_default())
        };
        div()
            .id("text-input")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus);
                    cx.stop_propagation();
                }),
            )
            .relative()
            .w_full()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(theme::surface(theme::p().crust))
            .border_1()
            .border_color(c(theme::p().blue))
            .font_family(theme::mono())
            .text_sm()
            .flex()
            .items_center()
            .child(
                div()
                    .text_color(c(if empty {
                        theme::p().overlay0
                    } else {
                        theme::p().text
                    }))
                    .child(shown),
            )
            .when(self.focus.is_focused(_window), |d| {
                d.child(div().w(px(1.5)).h(px(16.)).bg(c(theme::p().blue)))
            })
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, cx| {
                        window.handle_input(&focus, ElementInputHandler::new(bounds, entity), cx);
                    },
                )
                .absolute()
                .size_full(),
            )
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        _r: Range<usize>,
        _a: &mut Option<Range<usize>>,
        _w: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        None
    }
    fn selected_text_range(
        &mut self,
        _i: bool,
        _w: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let n = self.text.encode_utf16().count();
        Some(UTF16Selection {
            range: n..n,
            reversed: false,
        })
    }
    fn marked_text_range(&self, _w: &mut Window, _cx: &mut Context<Self>) -> Option<Range<usize>> {
        let start = self.text.encode_utf16().count();
        self.marked
            .as_ref()
            .map(|m| start..start + m.encode_utf16().count())
    }
    fn unmark_text(&mut self, _w: &mut Window, _cx: &mut Context<Self>) {
        self.marked = None;
    }
    fn replace_text_in_range(
        &mut self,
        _r: Option<Range<usize>>,
        text: &str,
        _w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked = None;
        self.text.push_str(&single_line(text));
        cx.notify();
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        _r: Option<Range<usize>>,
        text: &str,
        _s: Option<Range<usize>>,
        _w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = single_line(text);
        self.marked = (!text.is_empty()).then_some(text);
        cx.notify();
    }
    fn bounds_for_range(
        &mut self,
        _r: Range<usize>,
        bounds: Bounds<Pixels>,
        _w: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(bounds)
    }
    fn character_index_for_point(
        &mut self,
        _p: Point<Pixels>,
        _w: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

fn single_line(text: &str) -> String {
    text.lines()
        .next()
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_cannot_inject_newlines_or_terminal_controls() {
        assert_eq!(single_line("echo safe\nrm unsafe"), "echo safe");
        assert_eq!(single_line("hello\r\nworld"), "hello");
        assert_eq!(single_line("é\x1b[31m\0"), "é[31m");
    }
}
