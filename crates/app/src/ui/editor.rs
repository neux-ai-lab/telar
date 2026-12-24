//! The file viewer, beside the terminals: the file's name, its contents — as
//! they are on disk or as Git sees them changed — and tabs once several files
//! are open. Read-only throughout.
use std::ops::Range;
use std::path::Path;

use gpui::{
    Font, FontStyle, ListHorizontalSizingBehavior, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, Point, StyledText, TextRun, canvas, font, uniform_list,
};
use telarterm_syntax::Kind;

use crate::editor::{Change, DiffRow, Line, Mode, OpenFile, Pos};

use super::*;

/// Height of a code line; `uniform_list` needs one height for all rows.
const LINE_H: f32 = 19.;
/// Width of the line-number gutter, enough for five digits.
const GUTTER_W: f32 = 52.;
/// Width of the column with a diff line's sign.
const SIGN_W: f32 = 14.;
const CODE_SIZE: f32 = 12.5;

/// Colour of a painted run of code.
fn kind_color(kind: Kind) -> u32 {
    match kind {
        Kind::Keyword => ui::purple(),
        Kind::Type => ui::orange(),
        Kind::Function | Kind::Key => ui::blue(),
        Kind::Constant => ui::red(),
        Kind::String => ui::green(),
        Kind::Comment => ui::faint(),
        Kind::Property => ui::text2(),
        Kind::Operator | Kind::Punctuation => ui::muted(),
        Kind::Title => ui::purple(),
        Kind::Strong | Kind::Emphasis => ui::text(),
        Kind::Link => ui::blue(),
        Kind::Marker => ui::orange(),
    }
}

/// The coloured runs of a line, with the selected part of it marked. Drawing and
/// finding the character under the pointer share them, so the two agree.
fn text_runs(line: &Line, font: &Font, selected: Option<&Range<usize>>) -> Vec<TextRun> {
    let mut out = Vec::new();
    let mut at = 0;
    for (text, kind) in line.runs() {
        let mut font = font.clone();
        if matches!(kind, Some(Kind::Title | Kind::Strong)) {
            font.weight = FontWeight::BOLD;
        }
        if kind == Some(Kind::Emphasis) {
            font.style = FontStyle::Italic;
        }
        let end = at + text.len();
        let (from, to) = selected.map_or((end, end), |range| {
            (range.start.clamp(at, end), range.end.clamp(at, end))
        });
        for (len, marked) in [(from - at, false), (to - from, true), (end - to, false)] {
            if len > 0 {
                out.push(TextRun {
                    len,
                    font: font.clone(),
                    color: c(kind.map_or(ui::text2(), kind_color)),
                    background_color: marked.then(selection_color),
                    underline: None,
                    strikethrough: None,
                });
            }
        }
        at = end;
    }
    out
}

fn selection_color() -> Hsla {
    c(ui::blue()).opacity(0.3)
}

/// One line of code, painted. A selection that goes on to the next line shows
/// a little past the end of this one, so empty lines show it too.
fn painted(line: &Line, font: &Font, selected: Option<(Range<usize>, bool)>) -> Div {
    let continues = selected.as_ref().is_some_and(|(_, continues)| *continues);
    let runs = text_runs(line, font, selected.as_ref().map(|(range, _)| range));
    div()
        .flex()
        .items_center()
        .flex_shrink_0()
        .whitespace_nowrap()
        .when(!line.text.is_empty(), |d| {
            d.child(StyledText::new(line.text.clone()).with_runs(runs))
        })
        .when(continues, |d| {
            d.child(div().w(px(6.)).h(px(LINE_H)).bg(selection_color()))
        })
}

impl Telar {
    /// The place in the code nearest to a point of the window.
    pub(crate) fn code_position(&mut self, at: Point<Pixels>, window: &Window) -> Option<Pos> {
        let handle = self.editor.scroll().0.borrow().base_handle.clone();
        let origin = handle.bounds().origin + handle.offset();
        let file = self.editor.state.active_file()?;
        let last = file.row_count().checked_sub(1)?;
        let row = (((at.y - origin.y) / px(LINE_H)).max(0.) as usize).min(last);
        let gutter = match file.mode {
            Mode::File => GUTTER_W,
            Mode::Diff => GUTTER_W * 2. + SIGN_W,
        };
        let byte = file
            .code_at(row)
            .filter(|line| !line.text.is_empty())
            .map_or(0, |line| {
                window
                    .text_system()
                    .shape_line(
                        line.text.clone().into(),
                        px(CODE_SIZE),
                        &text_runs(line, &font(theme::mono()), None),
                        None,
                    )
                    .closest_index_for_x(at.x - origin.x - px(gutter))
            });
        Some(Pos { row, byte })
    }

    /// The viewer's piece, next to the terminals.
    pub(super) fn render_editor(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(file) = self.editor.state.active_file() else {
            return div().into_any_element();
        };
        let folder = self
            .checkout_of(&file.path)
            .and_then(|root| {
                file.path
                    .parent()?
                    .strip_prefix(root)
                    .ok()
                    .map(Path::to_path_buf)
            })
            .or_else(|| file.path.parent().map(Path::to_path_buf))
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let notice = match file.mode {
            Mode::File => file.notice.clone(),
            Mode::Diff => file.diff.as_ref().and_then(|diff| diff.notice.clone()),
        };
        let truncated = file.truncated;
        let lossy = file.lossy;
        let loading = file.loading || (file.mode == Mode::Diff && file.diff.is_none());
        let mut body = piece(theme::pane());
        body.style().flex_grow = Some(if self.editor_full() {
            1.
        } else {
            self.viewer_share()
        });
        body.debug_selector(|| "viewer".into())
            .flex_basis(px(0.))
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            // The last line stays clear of the rounded corners.
            .pb(px(6.))
            .when(self.editor.state.files.len() > 1, |d| {
                d.child(self.render_file_tabs(cx))
            })
            .child(self.render_editor_header(folder, cx))
            .when_some(notice, |d, notice| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .px(px(14.))
                        .py(px(8.))
                        .text_size(px(12.))
                        .text_color(c(ui::orange()))
                        .child(notice),
                )
            })
            .when(lossy, |d| {
                d.child(editor_note(
                    "This file is not valid UTF-8: it is shown with replacement characters.",
                ))
            })
            .when(truncated, |d| {
                d.child(editor_note("Only the first 100,000 lines are shown."))
            })
            .when(loading, |d| d.child(editor_note("Reading…")))
            .child(self.render_code(cx))
            .into_any_element()
    }

    /// The open files, in the order they were opened.
    fn render_file_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.editor.state.active;
        let tabs: Vec<AnyElement> = self
            .editor
            .state
            .files
            .iter()
            .enumerate()
            .map(|(i, file)| self.render_file_tab(i, file, i == active, cx))
            .collect();
        div()
            .id("file-tabs")
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(4.))
            .h(px(36.))
            .px(px(8.))
            .overflow_x_scroll()
            .border_b_1()
            .border_color(ui::divider())
            .children(tabs)
    }

    fn render_file_tab(
        &self,
        index: usize,
        file: &OpenFile,
        active: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .id(("file-tab", index as u64))
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(6.))
            .h(px(26.))
            .px_3()
            .rounded_full()
            .cursor_pointer()
            .font_family(theme::mono())
            .text_size(px(12.))
            .text_color(c(if active { ui::text() } else { ui::muted() }))
            .when(active, |d| d.bg(theme::glass(0.12)))
            .when(!active, |d| d.hover(|s| s.bg(theme::glass(0.06))))
            .child(file_icons::file_icon(&file.name(), false))
            .child(file.name())
            .child(
                icon_button(("file-tab-close", index as u64), icons::X, 18.).on_click(cx.listener(
                    move |this, _: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.close_file(index, window, cx);
                    },
                )),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.activate_file(index, cx);
            }))
            .into_any_element()
    }

    /// Name and folder of the active file, the File/Diff switch, and close.
    fn render_editor_header(&self, folder: String, cx: &mut Context<Self>) -> impl IntoElement {
        let file = self.editor.state.active_file();
        let name = file.map(OpenFile::name).unwrap_or_default();
        let index = self.editor.state.active;
        let mode = file.map(|file| file.mode).unwrap_or_default();
        let counts = file
            .and_then(|file| file.diff.as_ref())
            .map(|diff| (diff.added, diff.removed));
        let switch = |label: &'static str, for_mode: Mode| {
            let on = mode == for_mode;
            div()
                .id(label)
                .flex()
                .items_center()
                .h(px(20.))
                .px_2()
                .rounded_full()
                .cursor_pointer()
                .text_color(c(if on { ui::text() } else { ui::muted() }))
                .when(on, |d| d.bg(theme::glass(0.12)))
                .when(!on, |d| d.hover(|s| s.bg(theme::glass(0.06))))
                .child(label)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.set_file_mode(for_mode, cx);
                }))
        };
        let full = self.editor_full();
        let (resize_icon, resize_label) = if full {
            (icons::MINIMIZE_2, "Show terminals  Esc")
        } else {
            (icons::MAXIMIZE_2, "Full size  ⌘⇧J")
        };
        div()
            .id("viewer-header")
            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                if event.click_count() == 2 {
                    this.toggle_full_editor(window, cx);
                }
            }))
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(10.))
            .h(px(44.))
            .pl(px(16.))
            .pr(px(8.))
            .border_b_1()
            .border_color(ui::divider())
            .text_size(px(12.))
            .child(file_icons::file_icon(&name, false))
            .child(
                div()
                    .flex_shrink_0()
                    .max_w(px(260.))
                    .truncate()
                    .font_family(theme::mono())
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(theme::mono())
                    .text_size(px(11.5))
                    .text_color(c(ui::muted()))
                    .child(folder),
            )
            .when_some(counts, |d, (added, removed)| {
                d.child(files::line_counts(added, removed))
            })
            .child(
                div()
                    .flex()
                    .gap(px(2.))
                    .p(px(2.))
                    .rounded_full()
                    .bg(theme::well())
                    .child(switch("File", Mode::File))
                    .child(switch("Diff", Mode::Diff)),
            )
            .child(
                icon_button("viewer-full", resize_icon, 28.)
                    .tooltip(move |_, cx| workspace_menu::menu_tooltip(resize_label, cx))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.toggle_full_editor(window, cx);
                    })),
            )
            .child(
                icon_button("viewer-close", icons::X, 28.)
                    .tooltip(|_, cx| workspace_menu::menu_tooltip("Close file", cx))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.close_file(index, window, cx);
                    })),
            )
    }

    /// The file's lines, virtualized: only what the window shows is built.
    fn render_code(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(file) = self.editor.state.active_file() else {
            return div().flex_1().into_any_element();
        };
        let active = self.editor.state.active;
        let diff = file.mode == Mode::Diff;
        // Rows are read where they are, not copied: this runs on every frame of
        // the terminals next to it.
        let (count, widest) = if diff {
            file.diff
                .as_ref()
                .map_or((0, 0), |diff| (diff.rows.len(), diff.widest))
        } else {
            (file.lines.len(), file.widest)
        };
        let list = uniform_list(
            ("code", active as u64 * 2 + u64::from(diff)),
            count,
            cx.processor(move |this, range: Range<usize>, _, _| {
                let Some(file) = this.editor.state.active_file() else {
                    return Vec::new();
                };
                let font = font(theme::mono());
                range
                    .filter_map(|i| {
                        let selected = file
                            .selection
                            .zip(file.code_at(i))
                            .and_then(|(selection, line)| selection.on_row(i, &line.text));
                        if diff {
                            let row = file.diff.as_ref()?.rows.get(i)?;
                            Some(diff_line(i, row, &font, selected))
                        } else {
                            let line = file.lines.get(i)?;
                            Some(code_line(i, line, file.cursor == i, &font, selected))
                        }
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .with_width_from_item(Some(widest))
        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
        .track_scroll(self.editor.scroll())
        .size_full();
        let telar = cx.entity();
        let dragging = self.editor.drag.is_some();
        div()
            .debug_selector(|| "code".into())
            .relative()
            .flex_1()
            .min_h_0()
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.press_code(event, window, cx);
                }),
            )
            .child(list)
            // A drag goes on outside the code, so it listens to the whole window.
            .when(dragging, |d| {
                d.child(
                    canvas(
                        |_, _, _| (),
                        move |_, _, window, _| {
                            let moved = telar.clone();
                            window.on_mouse_event(
                                move |event: &MouseMoveEvent, phase, window, cx| {
                                    if !phase.bubble() {
                                        return;
                                    }
                                    moved.update(cx, |this, cx| {
                                        if event.pressed_button == Some(MouseButton::Left) {
                                            this.drag_code(event.position, window, cx);
                                        } else {
                                            // Released outside the window.
                                            this.release_code();
                                        }
                                    });
                                },
                            );
                            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                                if phase.capture() {
                                    telar.update(cx, |this, _| this.release_code());
                                }
                            });
                        },
                    )
                    .absolute()
                    .size_full(),
                )
            })
            .into_any_element()
    }
}

/// The gutter: a line number, or nothing where a side has none.
fn gutter(number: Option<usize>, width: f32, dim: bool) -> Div {
    div()
        .flex_shrink_0()
        .w(px(width))
        .pr(px(10.))
        .text_align(gpui::TextAlign::Right)
        .text_color(c(if dim { ui::faint() } else { ui::muted() }))
        .child(number.map(|n| (n + 1).to_string()).unwrap_or_default())
}

/// One line of the file: its number, then its painted text.
fn code_line(
    index: usize,
    line: &Line,
    on: bool,
    font: &Font,
    selected: Option<(Range<usize>, bool)>,
) -> AnyElement {
    code_row()
        .id(("code-line", index as u64))
        .when(on, |d| d.bg(theme::glass(0.06)))
        .child(gutter(Some(index), GUTTER_W, !on))
        .child(painted(line, font, selected))
        .into_any_element()
}

/// One row of the diff: both line numbers, the sign, then the painted text.
fn diff_line(
    index: usize,
    row: &DiffRow,
    font: &Font,
    selected: Option<(Range<usize>, bool)>,
) -> AnyElement {
    let DiffRow::Line {
        old,
        new,
        change,
        line,
    } = row
    else {
        let DiffRow::Hunk(header) = row else {
            unreachable!()
        };
        return code_row()
            .id(("diff-hunk", index as u64))
            .bg(theme::glass(0.05))
            .text_color(c(ui::muted()))
            .child(div().pl(px(10.)).truncate().child(header.clone()))
            .into_any_element();
    };
    let (sign, tint) = match change {
        Change::Added => ("+", Some(ui::green())),
        Change::Removed => ("−", Some(ui::red())),
        Change::Context => (" ", None),
    };
    code_row()
        .id(("diff-line", index as u64))
        .when_some(tint, |d, tint| d.bg(c(tint).opacity(0.10)))
        .child(gutter(*old, GUTTER_W, true))
        .child(gutter(*new, GUTTER_W, true))
        .child(
            div()
                .flex_shrink_0()
                .w(px(SIGN_W))
                .text_color(c(tint.unwrap_or(ui::faint())))
                .child(sign),
        )
        .child(painted(line, font, selected))
        .into_any_element()
}

/// Shared shape of every row of the code view.
fn code_row() -> Stateful<Div> {
    div()
        .id("code-row")
        .flex()
        .items_center()
        .h(px(LINE_H))
        .min_w_full()
        .pr(px(14.))
        .font_family(theme::mono())
        .text_size(px(CODE_SIZE))
        // As tall as the row, so a selection has no seams between lines.
        .line_height(px(LINE_H))
}

/// A one-line remark above the code, for what the reader has to know.
fn editor_note(text: &'static str) -> Div {
    div()
        .flex_shrink_0()
        .px(px(14.))
        .py(px(6.))
        .text_size(px(11.5))
        .text_color(c(ui::muted()))
        .child(text)
}

#[cfg(test)]
mod tests {
    use gpui::{Modifiers, TestAppContext, point};

    use super::*;

    #[gpui::test]
    fn dragging_over_a_file_selects_text_that_copies(cx: &mut TestAppContext) {
        let (dir, telar, cx) = test_window::toured(cx);
        let path = dir.path().join("a.txt");
        std::fs::write(&path, "año uno\n\n→ tres\n").unwrap();
        telar.update(cx, |t, cx| t.open_file(path, cx));
        cx.run_until_parked();
        let copied = |cx: &mut gpui::VisualTestContext| {
            cx.read_from_clipboard().and_then(|item| item.text())
        };

        let code = cx.debug_bounds("code").unwrap();
        let at = |x: f32, row: f32| code.origin + point(px(x), px((row + 0.5) * LINE_H));
        // From the start of the first line to past the end of the third, and
        // released outside the code.
        cx.simulate_mouse_down(at(GUTTER_W, 0.), MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(at(400., 2.), MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(point(px(1.), px(1.)), MouseButton::Left, Modifiers::none());
        assert!(telar.read_with(cx, |t, _| t.editor.drag.is_none()));
        cx.simulate_keystrokes("cmd-c");
        assert_eq!(copied(cx).as_deref(), Some("año uno\n\n→ tres"));

        // With nothing selected the clipboard is left alone.
        cx.simulate_click(at(GUTTER_W, 1.), Modifiers::none());
        assert_eq!(
            telar.read_with(cx, |t, _| t.editor.state.active_file().unwrap().cursor),
            1
        );
        cx.simulate_keystrokes("cmd-c");
        assert_eq!(copied(cx).as_deref(), Some("año uno\n\n→ tres"));

        cx.simulate_keystrokes("cmd-a cmd-c");
        assert_eq!(copied(cx).as_deref(), Some("año uno\n\n→ tres\n"));
    }
}
