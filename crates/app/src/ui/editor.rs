//! The file viewer: a strip of file tabs, the file's path, and its contents —
//! either as it is on disk or as Git sees it changed. Read-only throughout.
use gpui::uniform_list;
use telarterm_syntax::Kind;

use crate::editor::{Change, DiffRow, Line, Mode, OpenFile};

use super::*;

/// Height of a code line; `uniform_list` needs one height for all rows.
const LINE_H: f32 = 19.;
/// Width of the line-number gutter, enough for five digits.
const GUTTER_W: f32 = 52.;

/// Colour of a painted run of code.
fn kind_color(kind: Kind) -> u32 {
    match kind {
        Kind::Keyword => ui::purple(),
        Kind::Type => ui::orange(),
        Kind::Function => ui::blue(),
        Kind::Constant => ui::red(),
        Kind::String => ui::green(),
        Kind::Comment => ui::faint(),
        Kind::Property => ui::text2(),
        Kind::Operator | Kind::Punctuation => ui::muted(),
    }
}

/// One line of code as its painted runs, laid out as a single row of text.
fn painted(line: &Line) -> Div {
    div()
        .flex()
        .items_center()
        .flex_shrink_0()
        .children(line.runs().into_iter().map(|(text, kind)| {
            div()
                .whitespace_nowrap()
                .text_color(c(kind.map_or(ui::text2(), kind_color)))
                .child(text.to_string())
        }))
}

impl Telar {
    /// The workspace body while the viewer is open.
    pub(super) fn render_editor(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(file) = self.editor.state.active_file() else {
            return div().into_any_element();
        };
        let relative = self
            .files
            .root
            .as_ref()
            .and_then(|root| file.path.strip_prefix(root).ok())
            .unwrap_or(file.path.as_path())
            .to_string_lossy()
            .into_owned();
        let notice = match file.mode {
            Mode::File => file.notice.clone(),
            Mode::Diff => file.diff.as_ref().and_then(|diff| diff.notice.clone()),
        };
        let truncated = file.truncated;
        let lossy = file.lossy;
        let loading = file.loading || (file.mode == Mode::Diff && file.diff.is_none());
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(self.render_file_tabs(cx))
            .child(self.render_editor_path(relative, cx))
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
        let letter = self.files.change_letter(&file.path);
        div()
            .id(("file-tab", index as u64))
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(6.))
            .h(px(26.))
            .px_2()
            .rounded(px(7.))
            .cursor_pointer()
            .font_family(theme::mono())
            .text_size(px(12.))
            .text_color(c(if active { ui::text() } else { ui::muted() }))
            .when(active, |d| d.bg(theme::glass(0.12)))
            .when(!active, |d| d.hover(|s| s.bg(theme::glass(0.06))))
            .child(file.name())
            .when_some(letter, |d, letter| {
                d.child(
                    div()
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(c(match letter {
                            'A' => ui::green(),
                            'D' | 'U' => ui::red(),
                            _ => ui::orange(),
                        }))
                        .child(letter.to_string()),
                )
            })
            .child(
                div()
                    .id(("file-tab-close", index as u64))
                    .px(px(2.))
                    .text_color(c(ui::faint()))
                    .hover(|s| s.text_color(c(ui::text())))
                    .child("×")
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.close_file(index, cx);
                    })),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.activate_file(index, cx);
            }))
            .into_any_element()
    }

    /// Path of the active file, the File/Diff switch, and the way back.
    fn render_editor_path(&self, relative: String, cx: &mut Context<Self>) -> impl IntoElement {
        let file = self.editor.state.active_file();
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
                .rounded(px(5.))
                .cursor_pointer()
                .text_color(c(if on { ui::text() } else { ui::muted() }))
                .when(on, |d| d.bg(theme::glass(0.12)))
                .when(!on, |d| d.hover(|s| s.bg(theme::glass(0.06))))
                .child(label)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.set_file_mode(for_mode, cx);
                }))
        };
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .h(px(32.))
            .px(px(14.))
            .border_b_1()
            .border_color(ui::divider())
            .font_family(theme::mono())
            .text_size(px(11.5))
            .text_color(c(ui::muted()))
            .child(div().flex_1().min_w_0().truncate().child(relative))
            .when_some(counts, |d, (added, removed)| {
                d.child(
                    div()
                        .flex()
                        .gap_1p5()
                        .child(div().text_color(c(ui::green())).child(format!("+{added}")))
                        .child(div().text_color(c(ui::red())).child(format!("−{removed}"))),
                )
            })
            .child(
                div()
                    .flex()
                    .gap(px(2.))
                    .p(px(2.))
                    .rounded(px(7.))
                    .bg(theme::glass(0.05))
                    .child(switch("File", Mode::File))
                    .child(switch("Diff", Mode::Diff)),
            )
            .child(
                div()
                    .id("editor-back")
                    .cursor_pointer()
                    .hover(|s| s.text_color(c(ui::text())))
                    .child("Terminal ⌘J")
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_editor(cx))),
            )
    }

    /// The file's lines, virtualized: only what the window shows is built.
    fn render_code(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(file) = self.editor.state.active_file() else {
            return div().flex_1().into_any_element();
        };
        let active = self.editor.state.active;
        let diff = file.mode == Mode::Diff;
        let rows: std::rc::Rc<Vec<AnyRow>> = std::rc::Rc::new(match file.mode {
            Mode::File => file.lines.iter().cloned().map(AnyRow::Code).collect(),
            Mode::Diff => file
                .diff
                .iter()
                .flat_map(|diff| diff.rows.iter().cloned())
                .map(AnyRow::Diff)
                .collect(),
        });
        let count = rows.len();
        uniform_list(
            ("code", active as u64 * 2 + u64::from(diff)),
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let cursor = this.editor.state.active_file().map(|file| file.cursor);
                range
                    .filter_map(|i| match rows.get(i)? {
                        AnyRow::Code(line) => {
                            Some(code_line(i, line, cursor == Some(i) && !diff, cx))
                        }
                        AnyRow::Diff(row) => Some(diff_line(i, row)),
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(self.editor.scroll())
        .flex_1()
        .min_h_0()
        .into_any_element()
    }
}

/// A row of the code view: the file's own line, or a row of its diff.
enum AnyRow {
    Code(Line),
    Diff(DiffRow),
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
fn code_line(index: usize, line: &Line, on: bool, cx: &mut Context<Telar>) -> AnyElement {
    code_row()
        .id(("code-line", index as u64))
        .when(on, |d| d.bg(theme::glass(0.06)))
        .child(gutter(Some(index), GUTTER_W, !on))
        .child(painted(line))
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.place_cursor(index, cx)))
        .into_any_element()
}

/// One row of the diff: both line numbers, the sign, then the painted text.
fn diff_line(index: usize, row: &DiffRow) -> AnyElement {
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
                .w(px(14.))
                .text_color(c(tint.unwrap_or(ui::faint())))
                .child(sign),
        )
        .child(painted(line))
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
        .text_size(px(12.5))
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
