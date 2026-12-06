//! GPUI view that renders an alacritty grid and forwards input to the PTY.

use std::ops::Range;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use crate::backend::EventReceiver;
use alacritty_terminal::event::{Event, WindowSize};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::grid::Scroll;
use alacritty_terminal::index::{Column, Line, Point as GridPoint, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::vte::ansi::{CursorShape, Rgb};
use futures::StreamExt;
use gpui::{
    App, Bounds, ClipboardItem, Context, ElementInputHandler, EntityInputHandler, EventEmitter,
    FocusHandle, Focusable, Font, FontStyle, FontWeight, Hsla, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollWheelEvent, SharedString,
    StrikethroughStyle, Task, TextRun, UTF16Selection, UnderlineStyle, Window, canvas, div, fill,
    font, outline, point, prelude::*, px, size,
};

use crate::backend::{Backend, GridSize, SpawnOptions};
use crate::blocks;
use crate::colors::{self, Palette};
use crate::keys;

#[derive(Clone, Debug)]
pub enum TerminalEvent {
    TitleChanged,
    /// New output arrived.
    Activity,
    Bell,
    Exited,
    Overloaded(u64),
    /// A key was pressed while input is locked: the app should move typing to its own
    /// command field, inserting `text` when the key produced plain text.
    InputRedirect(Option<String>),
    /// ⌘V: the app decides what the clipboard holds (files, an image, text)
    /// and calls [`TerminalView::paste_text`] for plain text.
    PasteRequest,
}

/// Look & feel shared by all terminals (from the Ghostty config).
pub struct TermStyle {
    pub font_family: String,
    pub font_size: f32,
    pub palette: Arc<Palette>,
    pub padding_x: f32,
    pub padding_y: f32,
    pub background_opacity: f32,
    pub copy_on_select: bool,
    pub option_as_alt: telarterm_config::OptionAsAlt,
    pub block_style: blocks::Style,
}

impl TermStyle {
    pub fn from_config(cfg: &telarterm_config::Config) -> Self {
        Self {
            font_family: cfg.font_family.clone(),
            font_size: cfg.font_size,
            palette: Arc::new(Palette::from_config(cfg)),
            padding_x: cfg.padding_x,
            padding_y: cfg.padding_y,
            background_opacity: cfg.background_opacity,
            copy_on_select: cfg.copy_on_select,
            // Keyboard behavior belongs to Telar, never to the imported appearance.
            option_as_alt: telarterm_config::OptionAsAlt::default(),
            block_style: blocks::Style::Auto,
        }
    }
}

pub fn cursor_style(cfg: &telarterm_config::Config) -> alacritty_terminal::vte::ansi::CursorStyle {
    use telarterm_config::CursorStyle as C;
    alacritty_terminal::vte::ansi::CursorStyle {
        shape: match cfg.cursor_style {
            C::Block => CursorShape::Block,
            C::Bar => CursorShape::Beam,
            C::Underline => CursorShape::Underline,
            C::BlockHollow => CursorShape::HollowBlock,
        },
        blinking: cfg.cursor_blink,
    }
}

#[derive(Clone, Copy, Default)]
struct Geom {
    origin: Point<Pixels>,
    cell_width: Pixels,
    line_height: Pixels,
}

pub struct TerminalView {
    pub backend: Arc<Backend>,
    focus: FocusHandle,
    palette: Arc<Palette>,
    style: Arc<TermStyle>,
    block_style: blocks::Style,
    geom: Arc<Mutex<Geom>>,
    font: Font,
    font_size: Pixels,
    pub title: String,
    pub exited: bool,
    pub last_output: Instant,
    scroll_px: f32,
    selecting: bool,
    marked_text: Option<String>,
    /// While locked the PTY gets no keyboard input (the shell is idle at its prompt and
    /// the app's composer owns typing); copy and scrolling still work.
    input_locked: bool,
    _events: Task<()>,
}

impl EventEmitter<TerminalEvent> for TerminalView {}

impl Focusable for TerminalView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TerminalView {
    pub fn new(opts: SpawnOptions, cx: &mut Context<Self>) -> anyhow::Result<Self> {
        let (backend, rx) = Backend::spawn(opts)?;
        let style = TermStyle::from_config(&telarterm_config::Config::default());
        Ok(Self::from_backend(backend, rx, Arc::new(style), cx))
    }

    pub fn from_backend(
        backend: Backend,
        rx: EventReceiver,
        style: Arc<TermStyle>,
        cx: &mut Context<Self>,
    ) -> Self {
        let events = cx.spawn(async move |this, cx| Self::pump(this, rx, cx).await);
        Self {
            backend: Arc::new(backend),
            focus: cx.focus_handle(),
            palette: style.palette.clone(),
            block_style: style.block_style,
            geom: Default::default(),
            font: font(style.font_family.clone()),
            font_size: px(style.font_size),
            style,
            title: String::new(),
            exited: false,
            last_output: Instant::now(),
            scroll_px: 0.,
            selecting: false,
            marked_text: None,
            input_locked: false,
            _events: events,
        }
    }

    async fn pump(this: gpui::WeakEntity<Self>, mut rx: EventReceiver, cx: &mut gpui::AsyncApp) {
        while let Some(first) = rx.next().await {
            let batch = ready_batch(first, &mut rx);
            let saturated = batch.len() == MAX_EVENT_BATCH;
            let dropped = rx.take_dropped();
            if this
                .update(cx, |view, cx| {
                    view.handle_events(batch, cx);
                    if dropped > 0 {
                        cx.emit(TerminalEvent::Overloaded(dropped));
                    }
                })
                .is_err()
            {
                break;
            }
            if saturated {
                // Yield to input and frames even while a producer keeps refilling.
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(1))
                    .await;
            }
        }
    }

    fn handle_events(&mut self, events: Vec<Event>, cx: &mut Context<Self>) {
        let mut dirty = false;
        for event in events {
            match event {
                Event::Wakeup => {
                    self.last_output = Instant::now();
                    dirty = true;
                }
                Event::Title(t) => {
                    self.title = t;
                    cx.emit(TerminalEvent::TitleChanged);
                }
                Event::ResetTitle => {
                    self.title.clear();
                    cx.emit(TerminalEvent::TitleChanged);
                }
                Event::Bell => cx.emit(TerminalEvent::Bell),
                Event::PtyWrite(s) => self.backend.write(s.into_bytes()),
                Event::ClipboardStore(_, text) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(text))
                }
                Event::ClipboardLoad(_, format) => {
                    // Terminal output (including remote programs) is untrusted.
                    // Deny OSC 52 reads; only an explicit user paste may read
                    // the system clipboard. Reply empty so clients do not hang.
                    self.backend.write(format("").into_bytes());
                }
                Event::ColorRequest(index, format) => {
                    let colors = *self.backend.term.lock().colors();
                    if let Some(rgb) = self.palette.resolve_index(index, &colors) {
                        self.backend.write(format(rgb).into_bytes());
                    }
                }
                Event::TextAreaSizeRequest(format) => {
                    let g = *self.geom.lock().unwrap();
                    let s = self.backend.size();
                    self.backend.write(
                        format(WindowSize {
                            num_lines: s.rows as u16,
                            num_cols: s.cols as u16,
                            cell_width: f32::from(g.cell_width) as u16,
                            cell_height: f32::from(g.line_height) as u16,
                        })
                        .into_bytes(),
                    );
                }
                Event::ChildExit(_) | Event::Exit => {
                    if !self.exited {
                        self.exited = true;
                        cx.emit(TerminalEvent::Exited);
                    }
                }
                Event::MouseCursorDirty | Event::CursorBlinkingChange => {}
            }
        }
        if dirty {
            cx.emit(TerminalEvent::Activity);
            cx.notify();
        }
    }

    /// Origin and cell size of the grid as laid out in the last frame (debugging).
    /// Replace the ANSI and default colors without touching terminal state.
    pub fn set_palette(&mut self, palette: Arc<Palette>, cx: &mut Context<Self>) {
        self.palette = palette;
        cx.notify();
    }

    pub fn set_block_style(&mut self, style: blocks::Style, cx: &mut Context<Self>) {
        self.block_style = style;
        cx.notify();
    }

    pub fn debug_geom(&self) -> String {
        let g = *self.geom.lock().unwrap();
        format!(
            "origin=({:.0},{:.0}) cell={:.1}x{:.1}",
            f32::from(g.origin.x),
            f32::from(g.origin.y),
            f32::from(g.cell_width),
            f32::from(g.line_height)
        )
    }

    pub fn write_str(&self, s: &str) -> bool {
        !self.exited && self.backend.try_write(s.as_bytes().to_vec())
    }

    /// A program other than the shell owns the terminal (a TUI, an agent, a server…).
    pub fn program_running(&self) -> bool {
        self.mode().contains(TermMode::ALT_SCREEN) || self.backend.foreground_is_program()
    }

    pub fn set_input_locked(&mut self, locked: bool, cx: &mut Context<Self>) {
        if self.input_locked != locked {
            self.input_locked = locked;
            self.marked_text = None;
            cx.notify();
        }
    }

    /// Keys pressed while locked: copy stays local, everything else goes to the app.
    fn redirect_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        if ks.modifiers.platform {
            match ks.key.as_str() {
                "c" => {
                    if self.copy(cx) {
                        cx.stop_propagation();
                    }
                }
                "v" => {
                    cx.emit(TerminalEvent::PasteRequest);
                    cx.stop_propagation();
                }
                // App shortcuts (⌘T, ⌘D…) keep bubbling.
                _ => {}
            }
            return;
        }
        let text = (!ks.modifiers.control && !ks.modifiers.alt)
            .then(|| ks.key_char.clone())
            .flatten()
            .filter(|t| !t.is_empty() && !t.chars().any(char::is_control));
        cx.emit(TerminalEvent::InputRedirect(text));
        cx.stop_propagation();
    }

    fn mode(&self) -> TermMode {
        *self.backend.term.lock().mode()
    }

    fn scroll_to_bottom(&self) {
        let mut term = self.backend.term.lock();
        term.scroll_display(Scroll::Bottom);
        term.selection = None;
    }

    fn copy(&self, cx: &mut Context<Self>) -> bool {
        let text = self.backend.term.lock().selection_to_string();
        match text {
            Some(t) if !t.is_empty() => {
                cx.write_to_clipboard(ClipboardItem::new_string(t));
                true
            }
            _ => false,
        }
    }

    /// Writes `text` as a paste: bracketed when the program asked for it, so a
    /// shell or agent never runs pasted lines on its own.
    pub fn paste_text(&self, text: &str) {
        self.scroll_to_bottom();
        if self.mode().contains(TermMode::BRACKETED_PASTE) {
            let clean = text.replace('\x1b', "");
            self.backend
                .write(format!("\x1b[200~{clean}\x1b[201~").into_bytes());
        } else {
            self.backend
                .write(text.replace("\r\n", "\r").replace('\n', "\r").into_bytes());
        }
    }

    pub fn clear(&self) {
        self.backend.term.lock().grid_mut().clear_history();
        self.backend.write(b"\x0c".to_vec());
    }

    fn on_key_down(&mut self, ev: &KeyDownEvent, _w: &mut Window, cx: &mut Context<Self>) {
        if self.input_locked {
            self.redirect_key(ev, cx);
            return;
        }
        let ks = &ev.keystroke;
        if ks.modifiers.platform {
            match ks.key.as_str() {
                "c" => {
                    if self.copy(cx) {
                        cx.stop_propagation();
                    }
                }
                "v" => {
                    cx.emit(TerminalEvent::PasteRequest);
                    cx.stop_propagation();
                }
                "k" => {
                    self.clear();
                    cx.stop_propagation();
                }
                _ => {}
            }
            return;
        }
        if let Some(bytes) = keys::to_esc(ks, self.mode(), self.style.option_as_alt) {
            self.scroll_to_bottom();
            self.backend.write(bytes);
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn grid_point(&self, pos: Point<Pixels>) -> (GridPoint, Side) {
        let g = *self.geom.lock().unwrap();
        let size = self.backend.size();
        let x = f32::from(pos.x - g.origin.x).max(0.);
        let y = f32::from(pos.y - g.origin.y).max(0.);
        let cw = f32::from(g.cell_width).max(1.);
        let lh = f32::from(g.line_height).max(1.);
        let col = ((x / cw) as usize).min(size.cols.saturating_sub(1));
        let row = ((y / lh) as usize).min(size.rows.saturating_sub(1));
        let side = if (x / cw).fract() < 0.5 {
            Side::Left
        } else {
            Side::Right
        };
        let term = self.backend.term.lock();
        let offset = term.grid().display_offset();
        let line = Line(row as i32) - offset;
        let col = if !term.mode().contains(TermMode::ALT_SCREEN) {
            match blocks::layout(&*term, line, line).first() {
                Some(blocks::Row::Header(header)) => {
                    (header.command_start + col).min(term.columns().saturating_sub(1))
                }
                _ => col,
            }
        } else {
            col
        };
        (GridPoint::new(line, Column(col)), side)
    }

    fn on_mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus);
        let (p, side) = self.grid_point(ev.position);
        let ty = match ev.click_count {
            2 => SelectionType::Semantic,
            n if n >= 3 => SelectionType::Lines,
            _ => SelectionType::Simple,
        };
        self.backend.term.lock().selection = Some(Selection::new(ty, p, side));
        self.selecting = true;
        cx.notify();
    }

    fn on_mouse_move(&mut self, ev: &MouseMoveEvent, _w: &mut Window, cx: &mut Context<Self>) {
        if !self.selecting || ev.pressed_button != Some(MouseButton::Left) {
            return;
        }
        let (p, side) = self.grid_point(ev.position);
        if let Some(sel) = self.backend.term.lock().selection.as_mut() {
            sel.update(p, side);
        }
        cx.notify();
    }

    fn on_mouse_up(&mut self, ev: &MouseUpEvent, _w: &mut Window, cx: &mut Context<Self>) {
        self.selecting = false;
        let (point, _) = self.grid_point(ev.position);
        let clicked = {
            let mut term = self.backend.term.lock();
            let clicked = term.selection.as_ref().is_some_and(|s| s.is_empty());
            if clicked {
                term.selection = None;
            }
            clicked
                .then(|| {
                    let row = &term.grid()[point.line];
                    let line: String = row.into_iter().map(|cell| cell.c).collect();
                    url_at_column(&line, point.column.0)
                })
                .flatten()
        };
        if let Some(url) = clicked {
            std::thread::spawn(move || {
                let _ = std::process::Command::new("/usr/bin/open").arg(url).spawn();
            });
        }
        if self.style.copy_on_select {
            self.copy(cx);
        }
        cx.notify();
    }

    fn on_scroll(&mut self, ev: &ScrollWheelEvent, _w: &mut Window, cx: &mut Context<Self>) {
        let lh = self.geom.lock().unwrap().line_height;
        if lh <= px(0.) {
            return;
        }
        self.scroll_px += f32::from(ev.delta.pixel_delta(lh).y);
        let lines = (self.scroll_px / f32::from(lh)) as i32;
        if lines == 0 {
            return;
        }
        self.scroll_px -= lines as f32 * f32::from(lh);
        let mode = self.mode();
        if mode.intersects(TermMode::MOUSE_MODE) {
            let (col, row) = self.mouse_cell(ev.position);
            let report = mouse_wheel_report(lines > 0, col, row, mode);
            for _ in 0..lines.unsigned_abs() {
                self.backend.write(report.clone());
            }
        } else if mode.contains(TermMode::ALT_SCREEN) && mode.contains(TermMode::ALTERNATE_SCROLL) {
            let seq: &[u8] = match (lines > 0, mode.contains(TermMode::APP_CURSOR)) {
                (true, true) => b"\x1bOA",
                (true, false) => b"\x1b[A",
                (false, true) => b"\x1bOB",
                (false, false) => b"\x1b[B",
            };
            self.backend
                .write(seq.repeat(lines.unsigned_abs() as usize));
        } else {
            self.backend
                .term
                .lock()
                .scroll_display(Scroll::Delta(lines));
        }
        cx.notify();
    }

    /// Mouse reports use viewport coordinates, not the scrollback-adjusted grid line.
    fn mouse_cell(&self, pos: Point<Pixels>) -> (usize, usize) {
        let g = *self.geom.lock().unwrap();
        let size = self.backend.size();
        let col = ((f32::from(pos.x - g.origin.x).max(0.) / f32::from(g.cell_width).max(1.))
            as usize)
            .min(size.cols.saturating_sub(1));
        let row = ((f32::from(pos.y - g.origin.y).max(0.) / f32::from(g.line_height).max(1.))
            as usize)
            .min(size.rows.saturating_sub(1));
        (col, row)
    }
}

fn url_at_column(line: &str, column: usize) -> Option<String> {
    let chars: Vec<char> = line.chars().collect();
    let range = url_range_at_column(&chars, column)?;
    Some(chars[range].iter().collect())
}

fn url_range_at_column(chars: &[char], column: usize) -> Option<std::ops::Range<usize>> {
    let mut start = column.min(chars.len());
    let mut end = start;
    let is_url_char = |ch: char| !ch.is_whitespace() && !ch.is_control();
    while start > 0 && is_url_char(chars[start - 1]) {
        start -= 1;
    }
    while end < chars.len() && is_url_char(chars[end]) {
        end += 1;
    }
    let candidate: String = chars[start..end].iter().collect();
    let candidate = candidate.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '}']);
    if !(candidate.starts_with("https://") || candidate.starts_with("http://")) {
        return None;
    }
    let end = start + candidate.chars().count();
    (column >= start && column < end).then_some(start..end)
}

fn linked_url_ranges(line: &str) -> Vec<std::ops::Range<usize>> {
    let chars: Vec<char> = line.chars().collect();
    let mut ranges = Vec::new();
    let mut column = 0;
    while column < chars.len() {
        if let Some(range) = url_range_at_column(&chars, column) {
            column = range.end;
            ranges.push(range);
        } else {
            column += 1;
        }
    }
    ranges
}

#[cfg(test)]
mod url_tests {
    use super::{linked_url_ranges, url_at_column};

    #[test]
    fn clicked_http_urls_open_without_trailing_punctuation() {
        let line = "Visit https://example.com/path, then continue";
        let col = line.find("example").unwrap();
        assert_eq!(
            url_at_column(line, col).as_deref(),
            Some("https://example.com/path")
        );
    }

    #[test]
    fn arbitrary_terminal_text_is_not_opened() {
        assert_eq!(url_at_column("run server.js", 5), None);
    }

    #[test]
    fn visible_link_ranges_exclude_trailing_punctuation() {
        assert_eq!(linked_url_ranges("See https://example.com/test!")[0], 4..28);
    }
}

/// Encode an xterm wheel event (button 64 = up, 65 = down).
fn mouse_wheel_report(up: bool, col: usize, row: usize, mode: TermMode) -> Vec<u8> {
    let button = if up { 64 } else { 65 };
    let x = col + 33;
    let y = row + 33;
    if mode.contains(TermMode::SGR_MOUSE) {
        return format!("\x1b[<{button};{};{}M", col + 1, row + 1).into_bytes();
    }

    let mut report = b"\x1b[M".to_vec();
    report.push((button + 32) as u8);
    if mode.contains(TermMode::UTF8_MOUSE) {
        for coord in [x, y] {
            if let Some(ch) = char::from_u32(coord as u32) {
                let mut bytes = [0; 4];
                report.extend_from_slice(ch.encode_utf8(&mut bytes).as_bytes());
            }
        }
    } else {
        report.push(x.min(u8::MAX as usize) as u8);
        report.push(y.min(u8::MAX as usize) as u8);
    }
    report
}

const MAX_EVENT_BATCH: usize = 256;

fn ready_batch(first: Event, rx: &mut EventReceiver) -> Vec<Event> {
    let mut batch = vec![first];
    while batch.len() < MAX_EVENT_BATCH {
        let Some(event) = rx.try_recv() else {
            break;
        };
        batch.push(event);
    }
    batch
}

#[cfg(test)]
mod mouse_tests {
    use super::mouse_wheel_report;
    use alacritty_terminal::term::TermMode;

    #[test]
    fn wheel_uses_sgr_coordinates_when_enabled() {
        assert_eq!(
            mouse_wheel_report(true, 4, 2, TermMode::SGR_MOUSE),
            b"\x1b[<64;5;3M"
        );
        assert_eq!(
            mouse_wheel_report(false, 4, 2, TermMode::SGR_MOUSE),
            b"\x1b[<65;5;3M"
        );
    }

    #[test]
    fn wheel_uses_legacy_coordinates_without_sgr() {
        assert_eq!(
            mouse_wheel_report(true, 4, 2, TermMode::empty()),
            b"\x1b[M`%#"
        );
    }
}

/// One cell, resolved to concrete colors, ready to paint.
#[derive(Clone)]
struct PaintCell {
    c: char,
    zerowidth: Option<Vec<char>>,
    fg: Rgb,
    bg: Rgb,
    flags: Flags,
}

fn rgb_eq(a: Rgb, b: Rgb) -> bool {
    a.r == b.r && a.g == b.g && a.b == b.b
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let backend = self.backend.clone();
        let backend2 = self.backend.clone();
        let palette = self.palette.clone();
        let geom = self.geom.clone();
        let focused = self.focus.is_focused(window);
        let locked = self.input_locked;
        let font = self.font.clone();
        let font_size = self.font_size;
        let focus = self.focus.clone();
        let block_style = self.block_style;
        let entity = cx.entity();

        div()
            .id("terminal")
            .key_context("Terminal")
            .track_focus(&self.focus)
            .size_full()
            .bg(colors::to_hsla(self.palette.background()).opacity(self.style.background_opacity))
            .px(px(self.style.padding_x))
            .py(px(self.style.padding_y))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_scroll_wheel(cx.listener(Self::on_scroll))
            .child(
                canvas(
                    move |bounds, window, _cx| {
                        let ts = window.text_system();
                        let font_id = ts.resolve_font(&font);
                        let cell_width = ts
                            .advance(font_id, font_size, 'm')
                            .map(|s| s.width)
                            .unwrap_or(font_size * 0.6);
                        let line_height = (font_size * 1.35).round();
                        let cols =
                            (f32::from(bounds.size.width) / f32::from(cell_width)).floor() as usize;
                        let rows = (f32::from(bounds.size.height) / f32::from(line_height)).floor()
                            as usize;
                        backend.resize(
                            GridSize {
                                cols: cols.max(2),
                                rows: rows.max(1),
                            },
                            f32::from(cell_width),
                            f32::from(line_height),
                        );
                        let g = Geom {
                            origin: bounds.origin,
                            cell_width,
                            line_height,
                        };
                        *geom.lock().unwrap() = g;
                        (g, font)
                    },
                    move |bounds, (g, font), window, cx| {
                        // No IME/text input reaches the PTY while locked.
                        if !locked {
                            window.handle_input(
                                &focus,
                                ElementInputHandler::new(bounds, entity),
                                cx,
                            );
                        }
                        // Idle shell: its live prompt is redundant with the app's composer, so only
                        // prompts that ran a command (now history) are drawn.
                        paint_grid(
                            &backend2,
                            &palette,
                            block_style,
                            g,
                            font,
                            font_size,
                            focused,
                            locked,
                            window,
                            cx,
                        );
                    },
                )
                .size_full(),
            )
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_grid(
    backend: &Backend,
    palette: &Palette,
    block_style: blocks::Style,
    g: Geom,
    base_font: Font,
    font_size: Pixels,
    focused: bool,
    hide_prompt: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let grid = backend.size();
    let default_bg = palette.background();
    let mut rows: Vec<Vec<PaintCell>> = vec![Vec::with_capacity(grid.cols); grid.rows];
    let mut block_rows: Vec<blocks::Row> = Vec::new();
    let cursor;
    let cursor_color;
    {
        let term = backend.term.lock();
        let content = term.renderable_content();
        let overrides = content.colors;
        let offset = content.display_offset as i32;
        let selection = content.selection;
        let prompt_line = hide_prompt.then(|| term.grid().cursor.point.line);
        // Prompts become block headers, also while a command runs. The
        // alternate screen (vim, agents) is drawn untouched.
        if !term.mode().contains(TermMode::ALT_SCREEN) {
            let top = Line(-offset);
            let bottom = Line(-offset + grid.rows as i32 - 1);
            block_rows = blocks::layout(&*term, top, bottom);
            // Typing straight into the shell: keep its live prompt visible.
            let cursor_row = term.grid().cursor.point.line.0 + offset;
            if !hide_prompt
                && let Some(row) = usize::try_from(cursor_row)
                    .ok()
                    .and_then(|r| block_rows.get_mut(r))
            {
                *row = blocks::Row::Plain;
            }
        }
        cursor = content.cursor;
        cursor_color = palette.resolve(
            alacritty_terminal::vte::ansi::Color::Named(
                alacritty_terminal::vte::ansi::NamedColor::Cursor,
            ),
            overrides,
        );
        for cell in content.display_iter {
            if prompt_line == Some(cell.point.line) {
                continue;
            }
            let row = cell.point.line.0 + offset;
            if row < 0 || row as usize >= rows.len() {
                continue;
            }
            // Prompt rows are replaced by headers (painted below) or left empty.
            if block_rows
                .get(row as usize)
                .is_some_and(|kind| *kind != blocks::Row::Plain)
            {
                continue;
            }
            let flags = cell.flags;
            let mut fg = palette.resolve(cell.fg, overrides);
            let mut bg = palette.resolve(cell.bg, overrides);
            if flags.contains(Flags::DIM) {
                fg = Rgb {
                    r: (fg.r as f32 * 0.66) as u8,
                    g: (fg.g as f32 * 0.66) as u8,
                    b: (fg.b as f32 * 0.66) as u8,
                };
            }
            if flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if selection.is_some_and(|s| s.contains(cell.point)) {
                bg = palette.selection_bg;
                if let Some(sfg) = palette.selection_fg {
                    fg = sfg;
                }
            }
            if flags.contains(Flags::HIDDEN) {
                fg = bg;
            }
            rows[row as usize].push(PaintCell {
                c: cell.c,
                zerowidth: cell.zerowidth().map(<[char]>::to_vec),
                fg,
                bg,
                flags,
            });
        }
    }

    let cw = g.cell_width;
    let lh = g.line_height;
    let cursor_row = cursor.point.line.0;
    let cursor_col = cursor.point.column.0;
    let block_cursor = focused && !hide_prompt && matches!(cursor.shape, CursorShape::Block);

    for (r, cells) in rows.iter_mut().enumerate() {
        let y = g.origin.y + lh * r as f32;
        let line_text: String = cells.iter().map(|cell| cell.c).collect();
        let linked = linked_url_ranges(&line_text);
        let is_link = |column: usize| linked.iter().any(|range| range.contains(&column));

        // Block cursor: invert the cell under it before painting.
        if block_cursor
            && r as i32 == cursor_row
            && let Some(cell) = cells.get_mut(cursor_col)
        {
            cell.bg = cursor_color;
            cell.fg = palette.cursor_text.unwrap_or(default_bg);
        }

        // Backgrounds: merge runs of identical non-default colors.
        let mut c = 0;
        while c < cells.len() {
            let bg = cells[c].bg;
            let start = c;
            while c < cells.len() && rgb_eq(cells[c].bg, bg) {
                c += 1;
            }
            if !rgb_eq(bg, default_bg) {
                let origin = point(g.origin.x + cw * start as f32, y);
                window.paint_quad(fill(
                    Bounds::new(origin, size(cw * (c - start) as f32, lh)),
                    colors::to_hsla(bg),
                ));
            }
        }

        // Text: runs with identical style, broken at wide chars to keep column alignment.
        let mut c = 0;
        while c < cells.len() {
            let first = &cells[c];
            if first
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
                || (first.c == ' ' && first.zerowidth.is_none())
            {
                c += 1;
                continue;
            }
            let start = c;
            let link_start = is_link(start);
            let mut text = String::new();
            let style_mask = Flags::BOLD | Flags::ITALIC | Flags::UNDERLINE | Flags::STRIKEOUT;
            while c < cells.len() {
                let cell = &cells[c];
                if cell
                    .flags
                    .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
                {
                    break;
                }
                if c > start
                    && (!rgb_eq(cell.fg, first.fg)
                        || (cell.flags & style_mask) != (first.flags & style_mask)
                        || cell.flags.contains(Flags::WIDE_CHAR)
                        || is_link(c) != link_start)
                {
                    break;
                }
                append_cell_text(&mut text, cell.c, cell.zerowidth.as_deref());
                c += 1;
                if cell.flags.contains(Flags::WIDE_CHAR) {
                    break;
                }
            }
            let trimmed = text.trim_end();
            if trimmed.is_empty() {
                continue;
            }
            let mut font = base_font.clone();
            if first.flags.contains(Flags::BOLD) {
                font.weight = FontWeight::BOLD;
            }
            if first.flags.contains(Flags::ITALIC) {
                font.style = FontStyle::Italic;
            }
            let color: Hsla = colors::to_hsla(first.fg);
            let run = TextRun {
                len: trimmed.len(),
                font,
                color,
                background_color: None,
                underline: (first.flags.contains(Flags::UNDERLINE) || link_start).then(|| {
                    UnderlineStyle {
                        thickness: px(1.),
                        color: Some(color),
                        wavy: false,
                    }
                }),
                strikethrough: first
                    .flags
                    .contains(Flags::STRIKEOUT)
                    .then(|| StrikethroughStyle {
                        thickness: px(1.),
                        color: Some(color),
                    }),
            };
            let shaped = window.text_system().shape_line(
                SharedString::from(trimmed.to_string()),
                font_size,
                &[run],
                None,
            );
            let _ = shaped.paint(point(g.origin.x + cw * start as f32, y), lh, window, cx);
        }
    }

    for (r, kind) in block_rows.iter().enumerate() {
        if let blocks::Row::Header(header) = kind {
            paint_block_header(
                header,
                r,
                grid.cols,
                block_style,
                g,
                &base_font,
                font_size,
                window,
                cx,
            );
        }
    }

    // Non-block cursors.
    let visible_row = cursor_row >= 0 && (cursor_row as usize) < grid.rows;
    // No cursor at all (focused or hollow) on a hidden prompt.
    if visible_row && !hide_prompt && !matches!(cursor.shape, CursorShape::Hidden) && !block_cursor
    {
        let origin = point(
            g.origin.x + cw * cursor_col as f32,
            g.origin.y + lh * cursor_row as f32,
        );
        let color = colors::to_hsla(cursor_color);
        let quad = match (focused, cursor.shape) {
            (true, CursorShape::Beam) => fill(Bounds::new(origin, size(px(2.), lh)), color),
            (true, CursorShape::Underline) => fill(
                Bounds::new(point(origin.x, origin.y + lh - px(2.)), size(cw, px(2.))),
                color,
            ),
            _ => outline(
                Bounds::new(origin, size(cw, lh)),
                color,
                gpui::BorderStyle::Solid,
            ),
        };
        window.paint_quad(quad);
    }
}

/// Draws a command's header in place of its prompt row: a rule above it, the
/// command on the left and folder · duration · status on the right.
#[allow(clippy::too_many_arguments)]
fn paint_block_header(
    header: &blocks::Header,
    row: usize,
    cols: usize,
    preference: blocks::Style,
    g: Geom,
    base_font: &Font,
    font_size: Pixels,
    window: &mut Window,
    cx: &mut App,
) {
    let style = preference.resolve(header.detected_style);
    let (background, foreground, accent) = block_colors(style);
    let muted = colors::hsla(foreground).opacity(0.70);
    let failed = header
        .result
        .is_some_and(|r| r.exit.is_some_and(|e| e != 0));
    let y = g.origin.y + g.line_height * row as f32;
    let width = g.cell_width * cols as f32;
    window.paint_quad(fill(
        Bounds::new(point(g.origin.x, y), size(width, g.line_height)),
        colors::hsla(background),
    ));
    match style {
        blocks::Style::Lean => window.paint_quad(fill(
            Bounds::new(point(g.origin.x, y), size(px(3.), g.line_height)),
            colors::hsla(accent),
        )),
        blocks::Style::Rainbow => {
            let stripes = [0xff6b6b, 0xffc15a, 0x70d6a7, 0x78a9ff, 0xd38bff];
            let stripe_width = width / stripes.len() as f32;
            for (index, color) in stripes.into_iter().enumerate() {
                window.paint_quad(fill(
                    Bounds::new(
                        point(g.origin.x + stripe_width * index as f32, y),
                        size(stripe_width + px(1.), px(2.)),
                    ),
                    colors::hsla(color),
                ));
            }
        }
        blocks::Style::Powerline => window.paint_quad(fill(
            Bounds::new(point(g.origin.x, y), size(g.cell_width * 4., g.line_height)),
            colors::hsla(accent),
        )),
        blocks::Style::Powerlevel10k => {
            window.paint_quad(fill(
                Bounds::new(point(g.origin.x, y), size(width, px(2.))),
                colors::hsla(accent),
            ));
            window.paint_quad(fill(
                Bounds::new(
                    point(g.origin.x, y + g.line_height - px(2.)),
                    size(width, px(2.)),
                ),
                colors::hsla(accent),
            ));
        }
        blocks::Style::Starship => {
            window.paint_quad(outline(
                Bounds::new(
                    point(g.origin.x + px(1.), y + px(1.)),
                    size(width - px(2.), g.line_height - px(2.)),
                ),
                colors::hsla(accent),
                gpui::BorderStyle::Solid,
            ));
            window.paint_quad(fill(
                Bounds::new(point(g.origin.x, y), size(px(3.), g.line_height)),
                colors::hsla(accent),
            ));
        }
        blocks::Style::Classic | blocks::Style::Auto => {
            window.paint_quad(fill(
                Bounds::new(point(g.origin.x, y), size(width, px(1.))),
                colors::hsla(accent),
            ));
        }
    }
    let shape = |text: String, color: Hsla, bold: bool, window: &mut Window| {
        let mut font = base_font.clone();
        if bold {
            font.weight = FontWeight::BOLD;
        }
        let run = TextRun {
            len: text.len(),
            font,
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        window
            .text_system()
            .shape_line(SharedString::from(text), font_size, &[run], None)
    };
    let command = shape(
        header.command.clone(),
        colors::hsla(foreground),
        true,
        window,
    );
    let _ = command.paint(point(g.origin.x, y), g.line_height, window, cx);

    let mut meta = Vec::new();
    if let Some(cwd) = &header.cwd {
        meta.push(display_dir(cwd));
    }
    if let Some(ms) = header.result.and_then(|r| r.ms) {
        meta.push(format_duration(ms));
    }
    let (status, status_color) = match header.result {
        None => ("running".to_string(), muted),
        Some(r) if failed => (
            format!("✗ exit {}", r.exit.unwrap_or_default()),
            colors::hsla(0xffb4ab),
        ),
        Some(_) => ("✓".to_string(), colors::hsla(0xb8f1c2)),
    };
    let meta = shape(format!("{}  ", meta.join(" · ")), muted, false, window);
    let status = shape(status, status_color, false, window);
    // Right-aligned, but never over the command.
    let right = g.origin.x + width - g.cell_width - status.width;
    let meta_x = (right - meta.width).max(g.origin.x + command.width + g.cell_width * 2.);
    let _ = meta.paint(point(meta_x, y), g.line_height, window, cx);
    let _ = status.paint(point(meta_x + meta.width, y), g.line_height, window, cx);
}

fn block_colors(style: blocks::Style) -> (u32, u32, u32) {
    match style {
        blocks::Style::Auto | blocks::Style::Classic => (0x252a38, 0xf2f4ff, 0x8aa7ff),
        blocks::Style::Lean => (0x202b29, 0xe8fff5, 0x55c9a5),
        blocks::Style::Rainbow => (0x2b2237, 0xfff4fe, 0xe58cff),
        blocks::Style::Powerline => (0x1c2b3c, 0xf2f8ff, 0x174a63),
        blocks::Style::Starship => (0x292638, 0xf7f3ff, 0xc39bff),
        blocks::Style::Powerlevel10k => (0x30251f, 0xfff5e9, 0xffb45f),
    }
}

/// `~` for the home folder, like most prompts.
fn display_dir(cwd: &str) -> String {
    match std::env::var("HOME") {
        Ok(home) if !home.is_empty() && cwd == home => "~".into(),
        Ok(home) if !home.is_empty() && cwd.starts_with(&format!("{home}/")) => {
            format!("~{}", &cwd[home.len()..])
        }
        _ => cwd.to_string(),
    }
}

fn format_duration(ms: u64) -> String {
    match ms {
        0..=59_999 => format!("{:.2}s", ms as f64 / 1000.),
        _ => format!("{}m {}s", ms / 60_000, ms % 60_000 / 1000),
    }
}

fn append_cell_text(text: &mut String, c: char, zerowidth: Option<&[char]>) {
    text.push(c);
    if let Some(zerowidth) = zerowidth {
        text.extend(zerowidth.iter());
    }
}

impl EntityInputHandler for TerminalView {
    fn text_for_range(
        &mut self,
        _range: Range<usize>,
        _adjusted: &mut Option<Range<usize>>,
        _w: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _w: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: 0..0,
            reversed: false,
        })
    }

    fn marked_text_range(&self, _w: &mut Window, _cx: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked_text
            .as_ref()
            .map(|t| 0..t.encode_utf16().count())
    }

    fn unmark_text(&mut self, _w: &mut Window, _cx: &mut Context<Self>) {
        self.marked_text = None;
    }

    fn replace_text_in_range(
        &mut self,
        _range: Option<Range<usize>>,
        text: &str,
        _w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked_text = None;
        if text.is_empty() {
            return;
        }
        self.scroll_to_bottom();
        self.backend.write(text.as_bytes().to_vec());
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _range: Option<Range<usize>>,
        new_text: &str,
        _sel: Option<Range<usize>>,
        _w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked_text = (!new_text.is_empty()).then(|| new_text.to_string());
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range: Range<usize>,
        _element_bounds: Bounds<Pixels>,
        _w: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let g = *self.geom.lock().unwrap();
        let p = self.backend.cursor_point();
        let origin = point(
            g.origin.x + g.cell_width * p.column.0 as f32,
            g.origin.y + g.line_height * p.line.0.max(0) as f32,
        );
        Some(Bounds::new(origin, size(g.cell_width, g.line_height)))
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _w: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_combining_characters_from_terminal_cells() {
        let mut cell = alacritty_terminal::term::cell::Cell {
            c: 'e',
            ..Default::default()
        };
        cell.push_zerowidth('\u{301}');
        let mut text = String::new();
        append_cell_text(&mut text, cell.c, cell.zerowidth());
        assert_eq!(text, "e\u{301}");
    }

    #[test]
    fn block_styles_have_distinct_fixed_colors_independent_of_terminal_palette() {
        let styles = [
            blocks::Style::Lean,
            blocks::Style::Classic,
            blocks::Style::Rainbow,
            blocks::Style::Powerline,
            blocks::Style::Starship,
            blocks::Style::Powerlevel10k,
        ];
        let colors: Vec<_> = styles.into_iter().map(block_colors).collect();
        for (index, color) in colors.iter().enumerate() {
            assert!(!colors[..index].contains(color));
            let (background, foreground, _) = *color;
            // All foreground/background channel values differ substantially;
            // the fixed RGB palettes do not inherit terminal theme colors.
            let distance: i32 = [16, 8, 0]
                .into_iter()
                .map(|shift| {
                    let a = ((background >> shift) & 0xff) as i32;
                    let b = ((foreground >> shift) & 0xff) as i32;
                    (a - b).abs()
                })
                .sum();
            assert!(distance > 300);
        }
    }
}
