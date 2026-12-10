//! GPUI view that renders an alacritty grid and forwards input to the PTY.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use crate::backend::EventReceiver;
use alacritty_terminal::event::{Event, WindowSize};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::grid::Scroll;
use alacritty_terminal::index::{Column, Line, Point as GridPoint, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Term, TermMode};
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
use crate::header;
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
    /// Color commands in block headers like a shell highlighter.
    pub highlight_commands: bool,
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
            block_style: blocks::Style::Disabled,
            highlight_commands: false,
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
    highlight_commands: bool,
    branches: BranchCache,
    geom: Arc<Mutex<Geom>>,
    font: Font,
    font_size: Pixels,
    pub title: String,
    pub exited: bool,
    pub last_output: Instant,
    scroll_px: f32,
    selecting: bool,
    /// Button held while a TUI receives mouse reports, and the last reported cell.
    mouse_held: Option<u8>,
    mouse_cell_last: Option<(usize, usize)>,
    /// Last pointer position, and the cell under it while links react to hover
    /// (always, or with ⌘ held when a TUI takes the mouse).
    mouse_pos: Option<Point<Pixels>>,
    link_hover: Option<GridPoint>,
    hovering_link: bool,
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
            highlight_commands: style.highlight_commands,
            branches: Default::default(),
            geom: Default::default(),
            font: font(style.font_family.clone()),
            font_size: px(style.font_size),
            style,
            title: String::new(),
            exited: false,
            last_output: Instant::now(),
            scroll_px: 0.,
            selecting: false,
            mouse_held: None,
            mouse_cell_last: None,
            mouse_pos: None,
            link_hover: None,
            hovering_link: false,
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

    pub fn set_block_style(
        &mut self,
        style: blocks::Style,
        highlight_commands: bool,
        cx: &mut Context<Self>,
    ) {
        self.block_style = style;
        self.highlight_commands = highlight_commands;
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
        // A header draws the command at its own column: map back to the grid.
        let col = match blocks::layout(&*term, line, line).first() {
            Some(blocks::Row::Header(header)) if !term.mode().contains(TermMode::ALT_SCREEN) => {
                match header_line(
                    header,
                    self.block_style,
                    self.highlight_commands,
                    &self.palette,
                    &self.branches,
                    term.columns(),
                ) {
                    Some(drawn) => (header.command_start + col.saturating_sub(drawn.command_col()))
                        .min(term.columns().saturating_sub(1)),
                    None => col,
                }
            }
            _ => col,
        };
        (GridPoint::new(line, Column(col)), side)
    }

    /// The program asked for mouse events (xterm modes 1000/1002/1003). Shift
    /// keeps the mouse local, so text can still be selected.
    fn reports_mouse(&self, modifiers: &gpui::Modifiers) -> bool {
        self.mode().intersects(TermMode::MOUSE_MODE) && !modifiers.shift
    }

    fn report_mouse(
        &mut self,
        button: u8,
        pressed: bool,
        position: Point<Pixels>,
        modifiers: &gpui::Modifiers,
    ) {
        let (col, row) = self.mouse_cell(position);
        self.mouse_cell_last = Some((col, row));
        let report = mouse_report(
            button,
            modifier_bits(modifiers),
            pressed,
            col,
            row,
            self.mode(),
        );
        self.backend.write(report);
    }

    fn on_mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus);
        // ⌘-click opens a link even when a TUI takes the mouse.
        if ev.button == MouseButton::Left
            && ev.modifiers.platform
            && let Some(link) = self.link_under(ev.position)
        {
            open_url(link.url);
            cx.stop_propagation();
            return;
        }
        if self.reports_mouse(&ev.modifiers) {
            if let Some(button) = button_code(ev.button) {
                self.mouse_held = Some(button);
                self.report_mouse(button, true, ev.position, &ev.modifiers);
                cx.stop_propagation();
            }
            return;
        }
        if ev.button != MouseButton::Left {
            return;
        }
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
        self.mouse_pos = Some(ev.position);
        self.update_link_hover(&ev.modifiers, ev.pressed_button.is_some(), cx);
        let mode = self.mode();
        if mode.intersects(TermMode::MOUSE_MODE) && !self.selecting {
            // Drags (1002) while a button is held; any motion with 1003.
            let held = self.mouse_held.filter(|_| ev.pressed_button.is_some());
            let wanted = match held {
                Some(_) => mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION),
                None => mode.contains(TermMode::MOUSE_MOTION),
            };
            if wanted && Some(self.mouse_cell(ev.position)) != self.mouse_cell_last {
                // 32 marks motion; 3 is "no button".
                self.report_mouse(32 + held.unwrap_or(3), true, ev.position, &ev.modifiers);
            }
            return;
        }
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
        if let Some(button) = self.mouse_held.take() {
            if self.mode().intersects(TermMode::MOUSE_MODE) {
                self.report_mouse(button, false, ev.position, &ev.modifiers);
            }
            return;
        }
        if ev.button != MouseButton::Left || !self.selecting {
            return;
        }
        self.selecting = false;
        let (point, _) = self.grid_point(ev.position);
        let mut arrows = None;
        let clicked = {
            let mut term = self.backend.term.lock();
            let clicked = term.selection.as_ref().is_some_and(|s| s.is_empty());
            if clicked {
                term.selection = None;
            }
            let url = clicked
                .then(|| crate::links::link_at(&*term, point))
                .flatten()
                .map(|link| link.url);
            // A plain click in a program's input line moves its cursor there.
            if clicked
                && url.is_none()
                && ev.click_count == 1
                && !ev.modifiers.modified()
                && !self.input_locked
                && term.grid().display_offset() == 0
                && (term.mode().contains(TermMode::ALT_SCREEN)
                    || self.backend.foreground_is_program())
            {
                let cursor = term.grid().cursor.point;
                arrows = cursor_moves(&*term, cursor, point)
                    .map(|n| arrow_keys(n, term.mode().contains(TermMode::APP_CURSOR)));
            }
            url
        };
        if let Some(url) = clicked {
            open_url(url);
        }
        if let Some(arrows) = arrows.filter(|a| !a.is_empty()) {
            self.backend.write(arrows);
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
            let report = mouse_report(if lines > 0 { 64 } else { 65 }, 0, true, col, row, mode);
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
        self.update_link_hover(&ev.modifiers, false, cx);
        cx.notify();
    }

    /// Links react to the pointer unless a TUI takes the mouse; then only with ⌘,
    /// which is also what opens them there.
    fn links_active(&self, modifiers: &gpui::Modifiers) -> bool {
        modifiers.platform || !self.mode().intersects(TermMode::MOUSE_MODE)
    }

    fn link_under(&self, position: Point<Pixels>) -> Option<crate::links::Link> {
        let (point, _) = self.grid_point(position);
        crate::links::link_at(&*self.backend.term.lock(), point)
    }

    fn update_link_hover(
        &mut self,
        modifiers: &gpui::Modifiers,
        dragging: bool,
        cx: &mut Context<Self>,
    ) {
        let point = self
            .mouse_pos
            .filter(|_| !dragging && self.links_active(modifiers))
            .map(|pos| self.grid_point(pos).0);
        let hovering = self
            .mouse_pos
            .filter(|_| point.is_some())
            .and_then(|pos| self.link_under(pos))
            .is_some();
        let point = point.filter(|_| hovering);
        if point != self.link_hover || hovering != self.hovering_link {
            self.link_hover = point;
            self.hovering_link = hovering;
            cx.notify();
        }
    }

    fn on_modifiers_changed(
        &mut self,
        ev: &gpui::ModifiersChangedEvent,
        _w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_link_hover(&ev.modifiers, false, cx);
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

fn open_url(url: String) {
    std::thread::spawn(move || {
        let _ = std::process::Command::new("/usr/bin/open").arg(url).spawn();
    });
}

/// xterm button code: 0 left, 1 middle, 2 right.
fn button_code(button: MouseButton) -> Option<u8> {
    match button {
        MouseButton::Left => Some(0),
        MouseButton::Middle => Some(1),
        MouseButton::Right => Some(2),
        _ => None,
    }
}

/// xterm modifier bits: shift 4, meta 8, control 16.
fn modifier_bits(m: &gpui::Modifiers) -> u8 {
    (m.shift as u8) * 4 + (m.alt as u8) * 8 + (m.control as u8) * 16
}

/// Encode an xterm mouse event at a viewport cell. `button` is 0-2 for clicks
/// (+32 for motion) and 64/65 for the wheel; `pressed` is false on release.
fn mouse_report(
    button: u8,
    mods: u8,
    pressed: bool,
    col: usize,
    row: usize,
    mode: TermMode,
) -> Vec<u8> {
    if mode.contains(TermMode::SGR_MOUSE) {
        let end = if pressed { 'M' } else { 'm' };
        return format!("\x1b[<{};{};{}{end}", button + mods, col + 1, row + 1).into_bytes();
    }
    // Legacy reports cannot say which button was released.
    let code = if pressed { button } else { 3 } + mods;
    let (x, y) = (col + 33, row + 33);
    let mut report = b"\x1b[M".to_vec();
    report.push(code + 32);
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

/// Characters between the cursor and `target` when both sit on one line of
/// input (the same row, or rows joined by soft wraps); negative is leftward.
/// The target is clamped to just after the line's last character.
fn cursor_moves<T>(term: &Term<T>, cursor: GridPoint, target: GridPoint) -> Option<isize> {
    let grid = term.grid();
    let cols = term.columns();
    let (top, bottom) = if cursor.line <= target.line {
        (cursor.line, target.line)
    } else {
        (target.line, cursor.line)
    };
    let wrapped = (top.0..bottom.0).all(|line| {
        grid[Line(line)][Column(cols - 1)]
            .flags
            .contains(Flags::WRAPLINE)
    });
    if !wrapped {
        return None;
    }
    let row = &grid[target.line];
    let end = (0..cols)
        .rev()
        .find(|&c| row[Column(c)].c != ' ')
        .map_or(0, |c| c + 1);
    let target_col = if target.line == cursor.line {
        target.column.0.min(end.max(cursor.column.0))
    } else {
        target.column.0.min(end)
    };
    let target = GridPoint::new(target.line, Column(target_col));
    let (from, to, sign) = if cursor <= target {
        (cursor, target, 1)
    } else {
        (target, cursor, -1)
    };
    let mut count = 0isize;
    let mut point = from;
    while point < to {
        let flags = grid[point.line][point.column].flags;
        if !flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
            count += 1;
        }
        point = if point.column.0 + 1 >= cols {
            GridPoint::new(point.line + 1, Column(0))
        } else {
            GridPoint::new(point.line, point.column + 1)
        };
    }
    Some(count * sign)
}

fn arrow_keys(moves: isize, app_cursor: bool) -> Vec<u8> {
    let key: &[u8] = match (moves > 0, app_cursor) {
        (true, true) => b"\x1bOC",
        (true, false) => b"\x1b[C",
        (false, true) => b"\x1bOD",
        (false, false) => b"\x1b[D",
    };
    key.repeat(moves.unsigned_abs())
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
    use super::*;
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::term::Config;
    use alacritty_terminal::term::test::TermSize;
    use alacritty_terminal::vte::ansi::Processor;

    fn term(cols: usize, bytes: &str) -> Term<VoidListener> {
        let mut t = Term::new(Config::default(), &TermSize::new(cols, 4), VoidListener);
        let mut parser: Processor = Processor::new();
        parser.advance(&mut t, bytes.as_bytes());
        t
    }

    fn at(line: i32, col: usize) -> GridPoint {
        GridPoint::new(Line(line), Column(col))
    }

    #[test]
    fn wheel_uses_sgr_coordinates_when_enabled() {
        assert_eq!(
            mouse_report(64, 0, true, 4, 2, TermMode::SGR_MOUSE),
            b"\x1b[<64;5;3M"
        );
        assert_eq!(
            mouse_report(65, 0, true, 4, 2, TermMode::SGR_MOUSE),
            b"\x1b[<65;5;3M"
        );
    }

    #[test]
    fn wheel_uses_legacy_coordinates_without_sgr() {
        assert_eq!(
            mouse_report(64, 0, true, 4, 2, TermMode::empty()),
            b"\x1b[M`%#"
        );
    }

    #[test]
    fn clicks_report_press_release_and_drag() {
        let sgr = TermMode::SGR_MOUSE;
        assert_eq!(mouse_report(0, 0, true, 9, 0, sgr), b"\x1b[<0;10;1M");
        assert_eq!(mouse_report(0, 0, false, 9, 0, sgr), b"\x1b[<0;10;1m");
        assert_eq!(mouse_report(32, 16, true, 1, 1, sgr), b"\x1b[<48;2;2M");
        // Legacy release is button 3.
        assert_eq!(
            mouse_report(2, 0, false, 0, 0, TermMode::empty()),
            b"\x1b[M#!!"
        );
    }

    #[test]
    fn clicking_the_input_line_moves_the_cursor_with_arrows() {
        // Cursor after "> hello world" (column 13).
        let t = term(40, "> hello world");
        let cursor = t.grid().cursor.point;
        assert_eq!(cursor_moves(&t, cursor, at(0, 4)), Some(-9));
        // Past the end of the text stops at the end.
        assert_eq!(cursor_moves(&t, at(0, 2), at(0, 30)), Some(11));
        assert_eq!(arrow_keys(-2, false), b"\x1b[D\x1b[D");
        assert_eq!(arrow_keys(1, true), b"\x1bOC");
    }

    #[test]
    fn clicks_follow_soft_wraps_but_not_other_lines() {
        // 10 columns: "0123456789" wraps into "abc".
        let t = term(10, "0123456789abc\r\nnext");
        assert_eq!(cursor_moves(&t, at(1, 3), at(0, 5)), Some(-8));
        assert_eq!(cursor_moves(&t, at(2, 4), at(0, 5)), None);
    }

    #[test]
    fn wide_characters_count_once() {
        let t = term(20, "日本語abc");
        assert_eq!(cursor_moves(&t, t.grid().cursor.point, at(0, 2)), Some(-5));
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
        let highlight_commands = self.highlight_commands;
        let branches = self.branches.clone();
        let link_hover = self.link_hover;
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
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_modifiers_changed(cx.listener(Self::on_modifiers_changed))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if !*hovered {
                    this.mouse_pos = None;
                    this.link_hover = None;
                    this.hovering_link = false;
                    cx.notify();
                }
            }))
            .when(self.hovering_link, |d| d.cursor_pointer())
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::on_mouse_up))
            .on_mouse_up(MouseButton::Right, cx.listener(Self::on_mouse_up))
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
                            highlight_commands,
                            &branches,
                            g,
                            font,
                            font_size,
                            focused,
                            locked,
                            link_hover,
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
    highlight_commands: bool,
    branches: &BranchCache,
    g: Geom,
    base_font: Font,
    font_size: Pixels,
    focused: bool,
    hide_prompt: bool,
    link_hover: Option<GridPoint>,
    window: &mut Window,
    cx: &mut App,
) {
    let grid = backend.size();
    let default_bg = palette.background();
    let mut rows: Vec<Vec<PaintCell>> = vec![Vec::with_capacity(grid.cols); grid.rows];
    let mut block_rows: Vec<blocks::Row> = Vec::new();
    let cursor;
    let cursor_color;
    // Underlined cells of the hovered link, by viewport row.
    let mut link_cells: Vec<(usize, Range<usize>)> = Vec::new();
    {
        let term = backend.term.lock();
        if let Some(link) = link_hover.and_then(|point| crate::links::link_at(&*term, point)) {
            let offset = term.grid().display_offset() as i32;
            link_cells = link
                .spans
                .into_iter()
                .filter_map(|(line, cols)| Some((usize::try_from(line.0 + offset).ok()?, cols)))
                .collect();
        }
        let content = term.renderable_content();
        let overrides = content.colors;
        let offset = content.display_offset as i32;
        let selection = content.selection;
        let prompt_line = hide_prompt.then(|| term.grid().cursor.point.line);
        // Prompts become block headers, also while a command runs. The
        // alternate screen (vim, agents) is drawn untouched.
        // `Disabled` leaves prompts as the shell drew them.
        if block_style != blocks::Style::Disabled && !term.mode().contains(TermMode::ALT_SCREEN) {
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
        let is_link = |column: usize| {
            link_cells
                .iter()
                .any(|(row, cols)| *row == r && cols.contains(&column))
        };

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

    let rule = colors::to_hsla(palette.resolve(
        alacritty_terminal::vte::ansi::Color::Named(
            alacritty_terminal::vte::ansi::NamedColor::Foreground,
        ),
        &alacritty_terminal::term::color::Colors::default(),
    ))
    .opacity(0.12);
    for (r, kind) in block_rows.iter().enumerate() {
        if let blocks::Row::Header(header) = kind
            && let Some(line) = header_line(
                header,
                block_style,
                highlight_commands,
                palette,
                branches,
                grid.cols,
            )
        {
            paint_block_header(
                &line, r, grid.cols, rule, g, &base_font, font_size, window, cx,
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

/// Git branches seen by headers, per prompt: a block keeps the branch it ran on.
pub(crate) type BranchCache = Arc<Mutex<HashMap<(u64, String), Option<String>>>>;

/// The terminal theme's colors, as headers use them.
fn header_theme(palette: &Palette) -> header::Theme {
    use alacritty_terminal::vte::ansi::{Color, NamedColor};
    let no_overrides = alacritty_terminal::term::color::Colors::default();
    let named = |c| {
        let rgb = palette.resolve(Color::Named(c), &no_overrides);
        (rgb.r as u32) << 16 | (rgb.g as u32) << 8 | rgb.b as u32
    };
    header::Theme {
        foreground: named(NamedColor::Foreground),
        background: named(NamedColor::Background),
        gray: named(NamedColor::BrightBlack),
        red: named(NamedColor::Red),
        green: named(NamedColor::Green),
        yellow: named(NamedColor::Yellow),
        blue: named(NamedColor::Blue),
        magenta: named(NamedColor::Magenta),
        cyan: named(NamedColor::Cyan),
    }
}

/// What `style` draws for `header` in a row of `cols` cells (`None`: disabled).
fn header_line(
    header: &blocks::Header,
    style: blocks::Style,
    highlight_commands: bool,
    palette: &Palette,
    branches: &BranchCache,
    cols: usize,
) -> Option<header::Line> {
    if style == blocks::Style::Disabled {
        return None;
    }
    let branch = header.cwd.as_ref().and_then(|cwd| {
        let mut cache = branches.lock().unwrap();
        if cache.len() > 512 {
            cache.clear();
        }
        cache
            .entry((header.seq, cwd.clone()))
            .or_insert_with(|| header::git_branch(std::path::Path::new(cwd)))
            .clone()
    });
    let info = header::Info {
        seq: header.seq,
        dir: header.cwd.as_deref().map(display_dir).unwrap_or_default(),
        branch,
        command: header.command.clone(),
        ms: header.result.and_then(|r| r.ms),
        status: match header.result {
            None => header::Status::Running,
            Some(blocks::BlockResult {
                exit: Some(code), ..
            }) if code != 0 => header::Status::Failed(code),
            Some(_) => header::Status::Ok,
        },
    };
    let th = header_theme(palette);
    header::line(style, &info, th)
        .map(|line| {
            if highlight_commands {
                line.highlight_command(th)
            } else {
                line
            }
        })
        .map(|line| line.fit(cols))
}

/// A live sample of `style`: a passed, a failed and a running block, drawn
/// exactly as the terminal draws them, in the given theme and font.
pub fn block_preview(
    style: blocks::Style,
    highlight_commands: bool,
    palette: Arc<Palette>,
    font_family: impl Into<SharedString>,
    font_size: f32,
) -> impl IntoElement {
    let base_font = font(font_family.into());
    let font_size = px(font_size);
    let line_height = (font_size * 1.35).round();
    let samples = header::samples();
    let rows = samples.len() as f32;
    canvas(
        |_, _, _| {},
        move |bounds, _, window, cx| {
            let ts = window.text_system();
            let cell_width = ts
                .advance(ts.resolve_font(&base_font), font_size, 'm')
                .map(|s| s.width)
                .unwrap_or(font_size * 0.6);
            let cols = (f32::from(bounds.size.width) / f32::from(cell_width)).floor() as usize;
            let g = Geom {
                origin: bounds.origin,
                cell_width,
                line_height,
            };
            let theme = header_theme(&palette);
            let rule = colors::hsla(theme.foreground).opacity(0.12);
            for (row, info) in samples.iter().enumerate() {
                if let Some(line) = header::line(style, info, theme) {
                    let line = if highlight_commands {
                        line.highlight_command(theme)
                    } else {
                        line
                    };
                    let line = line.fit(cols);
                    paint_block_header(
                        &line, row, cols, rule, g, &base_font, font_size, window, cx,
                    );
                }
            }
        },
    )
    .w_full()
    .h(line_height * rows)
}

/// Draws a command's header in place of its prompt row: the style's pieces
/// and the command on the left, the right side flush with the last column.
#[allow(clippy::too_many_arguments)]
fn paint_block_header(
    line: &header::Line,
    row: usize,
    cols: usize,
    rule: Hsla,
    g: Geom,
    base_font: &Font,
    font_size: Pixels,
    window: &mut Window,
    cx: &mut App,
) {
    let y = g.origin.y + g.line_height * row as f32;
    let width = g.cell_width * cols as f32;
    if let Some(band) = line.band {
        window.paint_quad(fill(
            Bounds::new(point(g.origin.x, y), size(width, g.line_height)),
            colors::hsla(band),
        ));
    } else {
        window.paint_quad(fill(
            Bounds::new(point(g.origin.x, y), size(width, px(1.))),
            rule,
        ));
    }
    let mut col = 0;
    for piece in &line.left {
        paint_piece(piece, col, y, g, base_font, font_size, window, cx);
        col += piece.cells();
    }
    let right_start = cols.saturating_sub(header::cells(&line.right));
    if let Some(filler) = line.filler
        && right_start > col + 2
    {
        let from = col + 1;
        let cells = right_start - 1 - from;
        let x = g.origin.x + g.cell_width * from as f32;
        match filler {
            header::Filler::Rule(color) => window.paint_quad(fill(
                Bounds::new(
                    point(x, y + g.line_height / 2.),
                    size(g.cell_width * cells as f32, px(1.)),
                ),
                colors::hsla(color),
            )),
            header::Filler::Dots(color) => {
                let dots = header::Piece::Text {
                    text: "·".repeat(cells),
                    fg: color,
                    bg: None,
                    bold: false,
                };
                paint_piece(&dots, from, y, g, base_font, font_size, window, cx);
            }
        }
    }
    let mut col = right_start;
    for piece in &line.right {
        paint_piece(piece, col, y, g, base_font, font_size, window, cx);
        col += piece.cells();
    }
}

fn fill_polygon(window: &mut Window, points: &[Point<Pixels>], color: u32) {
    let mut path = gpui::PathBuilder::fill();
    path.add_polygon(points, true);
    if let Ok(path) = path.build() {
        window.paint_path(path, colors::hsla(color));
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_piece(
    piece: &header::Piece,
    col: usize,
    y: Pixels,
    g: Geom,
    base_font: &Font,
    font_size: Pixels,
    window: &mut Window,
    cx: &mut App,
) {
    use header::Dir;
    let x = g.origin.x + g.cell_width * col as f32;
    let (cw, lh) = (g.cell_width, g.line_height);
    let cell = |window: &mut Window, color: u32, cells: usize| {
        window.paint_quad(fill(
            Bounds::new(point(x, y), size(cw * cells as f32, lh)),
            colors::hsla(color),
        ))
    };
    // Powerline shape in the cell: tip in the middle of the far side.
    let arrow = |dir: Dir, inset: f32| match dir {
        Dir::Right => [
            point(x + cw * inset, y),
            point(x + cw * (1. - inset), y + lh / 2.),
            point(x + cw * inset, y + lh),
        ],
        Dir::Left => [
            point(x + cw * (1. - inset), y),
            point(x + cw * inset, y + lh / 2.),
            point(x + cw * (1. - inset), y + lh),
        ],
    };
    match piece {
        header::Piece::Text { text, fg, bg, bold } => {
            if let Some(bg) = bg {
                cell(window, *bg, piece.cells());
            }
            let mut font = base_font.clone();
            if *bold {
                font.weight = FontWeight::BOLD;
            }
            let run = TextRun {
                len: text.len(),
                font,
                color: colors::hsla(*fg),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let shaped = window.text_system().shape_line(
                SharedString::from(text.clone()),
                font_size,
                &[run],
                None,
            );
            let _ = shaped.paint(point(x, y), lh, window, cx);
        }
        header::Piece::Arrow { dir, color, behind } => {
            if let Some(behind) = behind {
                cell(window, *behind, 1);
            }
            fill_polygon(window, &arrow(*dir, 0.), *color);
        }
        header::Piece::Chevron { dir, color, bg } => {
            if let Some(bg) = bg {
                cell(window, *bg, 1);
            }
            let [a, b, c] = arrow(*dir, 0.2);
            let mut path = gpui::PathBuilder::stroke(px(1.));
            path.move_to(a);
            path.line_to(b);
            path.line_to(c);
            if let Ok(path) = path.build() {
                window.paint_path(path, colors::hsla(*color));
            }
        }
        header::Piece::Cap { dir, color } => {
            // A half-height radius on the outer side rounds the pill's end.
            let radius = (lh / 2.).min(cw);
            let corners = match dir {
                Dir::Left => gpui::Corners {
                    top_left: radius,
                    bottom_left: radius,
                    ..Default::default()
                },
                Dir::Right => gpui::Corners {
                    top_right: radius,
                    bottom_right: radius,
                    ..Default::default()
                },
            };
            window.paint_quad(
                fill(Bounds::new(point(x, y), size(cw, lh)), colors::hsla(*color))
                    .corner_radii(corners),
            );
        }
        header::Piece::Slant { dir, color, behind } => {
            if let Some(behind) = behind {
                cell(window, *behind, 1);
            }
            // Left of a segment end: ◤ ; right side of the row: ◢.
            let points = match dir {
                Dir::Right => [point(x, y), point(x + cw, y), point(x, y + lh)],
                Dir::Left => [point(x + cw, y), point(x + cw, y + lh), point(x, y + lh)],
            };
            fill_polygon(window, &points, *color);
        }
        header::Piece::Bar { color } => {
            window.paint_quad(fill(
                Bounds::new(point(x, y), size(px(3.), lh)),
                colors::hsla(*color),
            ));
        }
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
}
