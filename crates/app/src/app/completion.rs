//! Composer completions: connects the engine to the composer, each terminal's shell
//! session (integration state file or polled fallback) and persistent history.
//!
//! Every edit starts a new generation: instant providers answer inline, async ones
//! (files, Carapace, agent sessions) run on the background executor and are dropped
//! and cancelled by the next edit. Results of stale generations are ignored.
use super::*;
use crate::input::Decorations;
use crate::input::InputEvent;
use gpui::{KeyDownEvent, ScrollHandle};
use std::sync::{Arc, RwLock};
use std::time::SystemTime;
use telarterm_complete::providers::processes::{SharedProcesses, TerminalProcess};
use telarterm_complete::{
    self as complete, Action, AgentSpec, Batch, Cancellation, Engine, EngineConfig, HistoryEntry,
    HistoryIndex, HlKind, Kind, Lazy, Response, SessionSource, ShellContext, ShellKind,
};

/// While the menu is closed, async results only feed ghost text: wait for a pause.
const GHOST_DEBOUNCE: Duration = Duration::from_millis(90);
const HISTORY_LOAD: usize = 10_000;
const BROWSE_LIMIT: usize = 500;
/// Resting on a row this long opens the detail panel.
const HOVER_DETAIL: Duration = Duration::from_millis(500);

#[derive(Default)]
pub struct MenuState {
    pub open: bool,
    /// Index over completion rows followed by action rows.
    pub selected: usize,
    /// Ctrl-R: whole-line history instead of token completions.
    pub history: bool,
    /// Detail panel next to the list; on by default when the menu opens.
    pub detail: bool,
}

impl MenuState {
    pub(crate) fn opened() -> Self {
        Self {
            open: true,
            detail: true,
            ..Self::default()
        }
    }
}

/// What the composer sends: shell commands, or a prompt for a coding agent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ComposerMode {
    #[default]
    Command,
    Ai,
}

/// A row of the menu's "Actions" section.
#[derive(Clone, Debug)]
pub struct MenuAction {
    pub glyph: &'static str,
    pub color: u32,
    pub label: String,
    pub key: &'static str,
    pub action: Action,
}

/// Menu rows in display order (section headers included), shared by rendering
/// and keyboard scrolling so both agree on child indices.
#[derive(Clone, Debug, PartialEq)]
pub enum MenuRow {
    Header(String),
    Item(usize),
    Action(usize),
}

pub struct Completion {
    pub engine: Arc<Engine>,
    generation: u64,
    cancel: Cancellation,
    tasks: Vec<Task<()>>,
    request: Option<Arc<complete::Request>>,
    batches: Vec<Batch>,
    highlights: Vec<(std::ops::Range<usize>, HlKind, bool)>,
    pub response: Response,
    pub menu: MenuState,
    pub scroll: ScrollHandle,
    /// ↑/↓ history browsing: index into recent commands and the draft to restore.
    browse: Option<(usize, String)>,
    keep_browse: bool,
    /// Submitted commands waiting for their exit status: terminal → (row, command, sent).
    awaiting_exit: HashMap<i64, (i64, String, SystemTime)>,
    pub mode: ComposerMode,
    /// Programs in Telar terminals, read by the `kill` provider.
    pub processes: SharedProcesses,
    /// Detail-panel values computed on demand (`None` while running).
    pub lazy: HashMap<Lazy, Option<String>>,
    /// Only the row that armed the dwell timer may cancel it on pointer exit.
    hover: Option<(usize, Task<()>)>,
}

impl Completion {
    pub fn new(store: &Store, registry: &Registry) -> Self {
        let mut index = HistoryIndex::default();
        match store.recent_history(HISTORY_LOAD) {
            Ok(rows) => index.extend(rows.into_iter().map(|r| HistoryEntry {
                command: r.command,
                cwd: r.cwd,
                ts: r.ts,
                exit: r.exit,
            })),
            Err(err) => eprintln!("telar: could not load command history: {err}"),
        }
        let carapace = complete::sidecar::locate().map(|bin| {
            complete::sidecar::Sidecar::new(
                bin,
                Some(telarterm_workspace::default_data_dir().join("cache")),
            )
        });
        let agents = registry
            .agents
            .iter()
            .map(|a| AgentSpec {
                name: a.name.clone(),
                binaries: a.binaries.clone(),
                subcommands: a.completions.subcommands.clone(),
                flags: a.completions.flags.clone(),
                session_flags: a.completions.session_flags.clone(),
                sessions: a
                    .completions
                    .sessions
                    .as_deref()
                    .and_then(SessionSource::parse),
            })
            .collect();
        let processes = SharedProcesses::default();
        Self {
            engine: Arc::new(Engine::new(EngineConfig {
                carapace,
                agents,
                history: Some(Arc::new(RwLock::new(index))),
                terminal_processes: Some(processes.clone()),
            })),
            generation: 0,
            cancel: Cancellation::default(),
            tasks: Vec::new(),
            request: None,
            batches: Vec::new(),
            highlights: Vec::new(),
            response: Response::default(),
            menu: MenuState::default(),
            scroll: ScrollHandle::new(),
            browse: None,
            keep_browse: false,
            awaiting_exit: HashMap::new(),
            mode: ComposerMode::default(),
            processes,
            lazy: HashMap::new(),
            hover: None,
        }
    }

    /// Context actions after the completions: the focused row's secondary action
    /// and asking the AI about the current line.
    pub fn actions(&self, line: &str) -> Vec<MenuAction> {
        if self.menu.history {
            return Vec::new();
        }
        let mut out = Vec::new();
        let items = &self.response.items;
        let focus = self.menu.selected.min(items.len().saturating_sub(1));
        if let Some(s) = items.get(focus)
            && let Some(alt) = &s.candidate.alt
            && let Action::OpenWorktree { branch, .. } = &alt.action
        {
            out.push(MenuAction {
                glyph: "+",
                color: crate::theme::ui::green(),
                label: format!("Create worktree from {branch}"),
                key: "⌥↵",
                action: alt.action.clone(),
            });
        }
        let line = line.trim();
        if !line.is_empty() {
            out.push(MenuAction {
                glyph: "✦",
                color: crate::theme::ui::purple(),
                label: format!("Ask AI: \"{line}\""),
                key: "⌘I",
                action: Action::AskAi(line.to_string()),
            });
        }
        out
    }

    /// Rows in display order: sections of completions, then actions.
    pub fn rows(&self, actions: &[MenuAction]) -> Vec<MenuRow> {
        let mut rows = Vec::new();
        let mut group: Option<&str> = None;
        for (i, s) in self.response.items.iter().enumerate() {
            if group != Some(s.group()) {
                group = Some(s.group());
                rows.push(MenuRow::Header(s.group().to_string()));
            }
            rows.push(MenuRow::Item(i));
        }
        if !actions.is_empty() {
            rows.push(MenuRow::Header("Actions".into()));
            rows.extend((0..actions.len()).map(MenuRow::Action));
        }
        rows
    }

    fn cancel(&mut self) {
        self.cancel.cancel();
        self.cancel = Cancellation::default();
        self.tasks.clear();
    }

    /// Drops all in-flight work and UI state (target changed, program took over…).
    pub fn reset(&mut self) {
        self.cancel();
        self.generation += 1;
        self.request = None;
        self.batches.clear();
        self.response = Response::default();
        self.menu = MenuState::default();
        self.browse = None;
        self.hover = None;
    }

    pub fn awaiting_exit_remove(&mut self, id: i64) {
        self.awaiting_exit.remove(&id);
    }
}

impl Telar {
    /// Shell context for terminal `id`: the integration state file when present and
    /// complete, else polled cwd with Telar's own PATH. Also records exit statuses of
    /// commands submitted from the composer.
    pub(crate) fn shell_context(&mut self, id: i64) -> Arc<ShellContext> {
        let state = self.integration.as_ref().map(|i| i.state_file(id));
        let Some(entry) = self.terms.get_mut(&id) else {
            return Arc::default();
        };
        let mut status = None;
        if let Some(path) = state {
            let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
            if mtime.is_some() && mtime != entry.state_mtime {
                let parsed = std::fs::read_to_string(&path)
                    .ok()
                    .and_then(|text| ShellContext::from_state(&text, dirs::home_dir()));
                // A partial write has no `end` line: keep the old context, retry later.
                if let Some(ctx) = parsed {
                    entry.state_mtime = mtime;
                    status = ctx.last_status.zip(mtime);
                    entry.shell = Some(Arc::new(ctx));
                }
            }
        }
        let integrated = entry.shell.as_ref().is_some_and(|c| c.integrated);
        if !integrated && entry.shell.as_ref().is_none_or(|c| c.cwd != entry.cwd) {
            let shell = std::env::var("SHELL").unwrap_or_default();
            entry.shell = Some(Arc::new(ShellContext::fallback(
                ShellKind::from_program(&shell),
                entry.cwd.clone(),
                std::env::var("PATH").ok().as_deref(),
                std::env::vars_os()
                    .filter_map(|(k, _)| k.into_string().ok())
                    .collect(),
            )));
        }
        let ctx = entry.shell.clone().unwrap_or_default();
        if let Some((code, written)) = status {
            self.record_exit(id, code, written);
        }
        ctx
    }

    fn record_exit(&mut self, id: i64, code: i32, written: SystemTime) {
        // The prompt hook runs after the command: older writes are a previous prompt.
        if self
            .completion
            .awaiting_exit
            .get(&id)
            .is_none_or(|(_, _, sent)| written < *sent)
        {
            return;
        }
        let Some((row, command, _)) = self.completion.awaiting_exit.remove(&id) else {
            return;
        };
        if let Err(err) = self.store.set_history_exit(row, code) {
            eprintln!("telar: could not record exit status: {err}");
        }
        self.completion
            .engine
            .history()
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .set_exit(&command, code);
    }

    /// A command was sent to terminal `id` from the composer.
    pub(crate) fn record_submitted(&mut self, id: i64, command: &str) {
        self.completion.reset();
        // `ignorespace`: a leading space keeps a command out of history.
        if command.starts_with(' ') || command.trim().is_empty() {
            return;
        }
        let cwd = self.shell_context(id).cwd.clone();
        let ts = complete::engine::now();
        match self.store.add_history(command, Some(&cwd), Some(id), ts) {
            Ok(row) => {
                self.completion
                    .awaiting_exit
                    .insert(id, (row, command.to_string(), SystemTime::now()));
            }
            Err(err) => eprintln!("telar: could not save history: {err}"),
        }
        self.completion
            .engine
            .history()
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .push(HistoryEntry {
                command: command.to_string(),
                cwd: Some(cwd),
                ts,
                exit: None,
            });
    }

    /// Recomputes highlights, ghost text and menu items after any composer edit.
    pub(crate) fn composer_changed(&mut self, cx: &mut Context<Self>) {
        self.completion.hover = None;
        if !std::mem::take(&mut self.completion.keep_browse) {
            self.completion.browse = None;
        }
        let Some(id) = self.active_ws().and_then(|ws| ws.active_terminal()) else {
            return;
        };
        if self.completion.mode == ComposerMode::Ai {
            // Prompts are prose: no shell completion or highlighting.
            self.completion.cancel();
            self.completion.generation += 1;
            self.completion.request = None;
            self.completion.batches.clear();
            self.completion.highlights.clear();
            self.completion.menu = MenuState::default();
            return self.apply_response(Response::default(), cx);
        }
        let (text, cursor) = {
            let input = self.command_input.read(cx);
            (input.text().to_string(), input.cursor())
        };
        self.completion.cancel();
        self.completion.generation += 1;
        let generation = self.completion.generation;
        if text.trim().is_empty() && !self.completion.menu.open {
            // Nothing to complete or highlight: skip listing every command on PATH.
            self.completion.request = None;
            self.completion.batches.clear();
            self.completion.highlights.clear();
            return self.apply_response(Response::default(), cx);
        }
        let ctx = self.shell_context(id);
        let engine = self.completion.engine.clone();
        let req = engine.request(&text, cursor, ctx.clone(), generation);
        self.completion.highlights = engine.highlight(&text, &ctx);
        let (response, pending) = if self.completion.menu.history {
            (engine.history_menu(&req), Vec::new())
        } else {
            let (batches, pending) = engine.instant(&req);
            let response = engine.respond(&req, &batches, pending.len());
            self.completion.batches = batches;
            (response, pending)
        };
        self.completion.request = Some(req.clone());
        self.completion.menu.selected = 0;
        self.apply_response(response, cx);

        let delay = if self.completion.menu.open {
            Duration::ZERO
        } else {
            GHOST_DEBOUNCE
        };
        for provider in pending {
            let req = req.clone();
            let cancel = self.completion.cancel.clone();
            self.completion.tasks.push(cx.spawn(async move |this, cx| {
                if !delay.is_zero() {
                    cx.background_executor().timer(delay).await;
                }
                let batch = cx
                    .background_executor()
                    .spawn({
                        let req = req.clone();
                        async move { Engine::run(provider.as_ref(), &req, &cancel) }
                    })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.completion_arrived(req.generation, batch, cx)
                });
            }));
        }
    }

    fn completion_arrived(
        &mut self,
        generation: u64,
        batch: Option<Batch>,
        cx: &mut Context<Self>,
    ) {
        if generation != self.completion.generation {
            return;
        }
        let Some(req) = self.completion.request.clone() else {
            return;
        };
        if let Some(batch) = batch {
            self.completion.batches.push(batch);
        }
        let pending = self.completion.response.pending.saturating_sub(1);
        let response = self
            .completion
            .engine
            .respond(&req, &self.completion.batches, pending);
        self.apply_response(response, cx);
    }

    fn apply_response(&mut self, response: Response, cx: &mut Context<Self>) {
        let menu = &mut self.completion.menu;
        if menu.open && response.items.is_empty() && response.pending == 0 && !menu.history {
            *menu = MenuState::default();
        }
        if let Some((index, _)) = &self.completion.hover
            && (!menu.open
                || self.completion.response.items.get(*index) != response.items.get(*index))
        {
            self.completion.hover = None;
        }
        self.completion.response = response;
        let len = self.menu_len(cx);
        self.completion.menu.selected = self.completion.menu.selected.min(len.saturating_sub(1));
        self.request_lazy(cx);
        self.refresh_composer_colors(cx);
        cx.notify();
    }

    pub(super) fn refresh_composer_colors(&self, cx: &mut Context<Self>) {
        let comp = &self.completion;
        let decorations = Decorations {
            highlights: comp
                .highlights
                .iter()
                .map(|(range, kind, valid)| {
                    (range.clone(), crate::theme::composer_color(*kind, *valid))
                })
                .collect(),
            ghost: if comp.menu.open {
                None
            } else {
                comp.response.ghost.clone().map(Into::into)
            },
        };
        self.command_input
            .update(cx, |input, cx| input.set_decorations(decorations, cx));
    }

    /// Composer keys handled before the text input. Returns true if consumed.
    pub(crate) fn composer_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.command_input.read(cx).is_composing() {
            return false;
        }
        let ks = &ev.keystroke;
        let m = &ks.modifiers;
        let plain = !m.platform && !m.control && !m.alt && !m.function;
        if ks.key == "i" && m.platform && !m.alt && !m.control {
            self.toggle_composer_mode(cx);
            return true;
        }
        if self.completion.mode == ComposerMode::Ai {
            return false;
        }
        let open = self.completion.menu.open;
        let has_rows = self.menu_len(cx) > 0;
        let browsing = self.completion.browse.is_some();
        let empty = self.command_input.read(cx).text().is_empty();
        let detail = self.completion.menu.detail;
        let showing_detail =
            detail && self.completion.menu.selected < self.completion.response.items.len();
        match ks.key.as_str() {
            "tab" if plain && m.shift && open => self.move_selection(-1, cx),
            "tab" if plain && m.shift => self.open_completion_choices(cx),
            "space" if m.control && !m.platform && !m.alt && !m.shift && !m.function => {
                if !open {
                    self.open_completion_choices(cx);
                }
            }
            "tab" if plain => self.tab(cx),
            "down" if open && plain => self.move_selection(1, cx),
            "up" if open && plain => self.move_selection(-1, cx),
            "n" if open && m.control => self.move_selection(1, cx),
            "p" if open && m.control => self.move_selection(-1, cx),
            "enter" if open && m.alt && !m.platform && has_rows => self.secondary(window, cx),
            "enter" if open && plain && has_rows => {
                self.activate(self.completion.menu.selected, window, cx)
            }
            "escape" if open && showing_detail => self.set_detail(false, cx),
            "escape" if open => self.close_menu(cx),
            "right" if open && plain && !m.shift => self.set_detail(true, cx),
            "left" if open && plain && !m.shift && detail => self.set_detail(false, cx),
            "." if open && m.platform && !m.alt && !m.control => self.set_detail(!detail, cx),
            "right" | "end" if !open && plain && self.command_input.read(cx).has_ghost() => {
                self.accept_ghost(false, cx)
            }
            "right" if !open && m.alt && self.command_input.read(cx).has_ghost() => {
                self.accept_ghost(true, cx)
            }
            "up" if !open && plain && (empty || browsing) => self.browse(1, cx),
            "down" if !open && plain && browsing => self.browse(-1, cx),
            "r" if m.control && !m.platform => {
                if open && self.completion.menu.history {
                    self.move_selection(1, cx);
                } else {
                    self.completion.menu = MenuState {
                        history: true,
                        ..MenuState::opened()
                    };
                    self.composer_changed(cx);
                }
            }
            "c" if m.control && !m.platform => {
                if empty {
                    if let Some(e) = self
                        .active_ws()
                        .and_then(|ws| ws.active_terminal())
                        .and_then(|id| self.terms.get(&id))
                    {
                        e.view.read(cx).write_str("\x03");
                    }
                } else {
                    self.completion.reset();
                    self.command_input.update(cx, |input, cx| input.clear(cx));
                }
            }
            _ => return false,
        }
        true
    }

    /// Completion rows plus action rows.
    fn menu_len(&self, cx: &gpui::App) -> usize {
        let text = self.command_input.read(cx).text();
        self.completion.response.items.len() + self.completion.actions(text).len()
    }

    pub(crate) fn toggle_composer_mode(&mut self, cx: &mut Context<Self>) {
        let mode = match self.completion.mode {
            ComposerMode::Command => ComposerMode::Ai,
            ComposerMode::Ai => ComposerMode::Command,
        };
        self.set_composer_mode(mode, cx);
    }

    pub(crate) fn set_composer_mode(&mut self, mode: ComposerMode, cx: &mut Context<Self>) {
        self.completion.mode = mode;
        self.completion.menu = MenuState::default();
        let placeholder = match mode {
            ComposerMode::Command => "Type a command…",
            ComposerMode::Ai => "Ask the AI…",
        };
        self.command_input
            .update(cx, |input, cx| input.set_placeholder(placeholder, cx));
        self.composer_changed(cx);
        cx.notify();
    }

    pub(crate) fn set_detail(&mut self, open: bool, cx: &mut Context<Self>) {
        self.completion.hover = None;
        // Allow an early shortcut to arm the panel while Tab loads its first rows,
        // but don't open details for an Actions row.
        if open
            && (self.completion.menu.selected >= self.completion.response.items.len()
                && !(self.completion.response.items.is_empty()
                    && self.completion.response.pending > 0))
        {
            return;
        }
        self.completion.menu.detail = open;
        self.request_lazy(cx);
        cx.notify();
    }

    /// Starts computing the selected row's on-demand detail value, once.
    fn request_lazy(&mut self, cx: &mut Context<Self>) {
        if !self.completion.menu.open || !self.completion.menu.detail {
            return;
        }
        let Some((_, lazy)) = self
            .completion
            .response
            .items
            .get(self.completion.menu.selected)
            .and_then(|s| s.candidate.detail.as_ref())
            .and_then(|d| d.lazy.clone())
        else {
            return;
        };
        if self.completion.lazy.contains_key(&lazy) {
            return;
        }
        self.completion.lazy.insert(lazy.clone(), None);
        cx.spawn(async move |this, cx| {
            let key = lazy.clone();
            let value = cx
                .background_executor()
                .spawn(async move {
                    match &lazy {
                        Lazy::GitDiff { repo, base, branch } => {
                            complete::providers::git::diff_summary(repo, base, branch)
                        }
                    }
                })
                .await
                .unwrap_or_else(|| "—".into());
            let _ = this.update(cx, |this, cx| {
                this.completion.lazy.insert(key, Some(value));
                cx.notify();
            });
        })
        .detach();
    }

    /// Hovering a row for a moment selects it and opens its details.
    pub(crate) fn hover_row(&mut self, index: usize, hovered: bool, cx: &mut Context<Self>) {
        if !hovered {
            if self
                .completion
                .hover
                .as_ref()
                .is_some_and(|(row, _)| *row == index)
            {
                self.completion.hover = None;
            }
            return;
        }
        if !self.completion.menu.open
            || (self.completion.menu.detail && self.completion.menu.selected == index)
        {
            return;
        }
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HOVER_DETAIL).await;
            let _ = this.update(cx, |this, cx| {
                if this.completion.menu.open && index < this.completion.response.items.len() {
                    this.completion.menu.selected = index;
                    this.set_detail(true, cx);
                }
            });
        });
        self.completion.hover = Some((index, task));
    }

    /// ↵ on a row: run it (checkout, cd, scripts…), complete it, or do the action.
    pub(crate) fn activate(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let items = self.completion.response.items.len();
        if index >= items {
            let text = self.command_input.read(cx).text().to_string();
            if let Some(a) = self.completion.actions(&text).get(index - items) {
                let action = a.action.clone();
                self.perform(action, window, cx);
            }
            return;
        }
        let s = self.completion.response.items[index].clone();
        if !s.candidate.run {
            return self.accept(index, cx);
        }
        let text = self.command_input.read(cx).text().to_string();
        let mut line = text.clone();
        if line.get(s.replace.clone()).is_some() {
            line.replace_range(s.replace.clone(), &s.candidate.replacement);
        }
        self.submit_line(line.trim_end().to_string(), cx);
    }

    /// ⌥↵: the selected row's secondary action.
    fn secondary(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let index = self.completion.menu.selected;
        let items = &self.completion.response.items;
        match items.get(index) {
            Some(s) => {
                if let Some(alt) = s.candidate.alt.clone() {
                    self.perform(alt.action, window, cx);
                }
            }
            None => self.activate(index, window, cx),
        }
    }

    /// Replaces the draft with `line` and sends it like ↵ would.
    pub(crate) fn submit_line(&mut self, line: String, cx: &mut Context<Self>) {
        self.completion.menu = MenuState::default();
        self.command_input.update(cx, |input, cx| {
            input.set_text(&line, cx);
            cx.emit(InputEvent::Submit(line.clone()));
        });
    }

    pub(crate) fn perform(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        self.completion.menu = MenuState::default();
        let clear = |this: &mut Self, cx: &mut Context<Self>| {
            this.completion.reset();
            this.command_input.update(cx, |input, cx| input.clear(cx));
        };
        match action {
            Action::Run(line) => self.submit_line(line, cx),
            Action::RunInNewTerminal(line) => {
                clear(self, cx);
                let cwd = self.active_cwd();
                self.new_terminal(cwd, window, cx);
                if let Some(id) = self.active_ws().and_then(|ws| ws.active_terminal())
                    && let Some(e) = self.terms.get(&id)
                    && e.view.read(cx).write_str(&format!("{line}\r"))
                {
                    self.record_submitted(id, &line);
                }
            }
            Action::OpenWorktree { repo, branch } => {
                clear(self, cx);
                let existing = self.repos.get(&repo).and_then(|trees| {
                    trees
                        .iter()
                        .find(|w| w.branch.as_deref() == Some(branch.as_str()))
                        .map(|w| w.path.clone())
                });
                match existing {
                    Some(path) => self.new_terminal(Some(path), window, cx),
                    None => self.create_worktree(repo, branch, window, cx),
                }
            }
            Action::OpenInZed(path) => {
                clear(self, cx);
                self.open_in_zed(path, cx);
            }
            Action::FocusTerminal(id) => {
                clear(self, cx);
                self.show_terminal(id, window, cx);
            }
            Action::AskAi(prompt) => {
                self.command_input
                    .update(cx, |input, cx| input.set_text(&prompt, cx));
                self.set_composer_mode(ComposerMode::Ai, cx);
            }
        }
        cx.notify();
    }

    fn active_cwd(&self) -> Option<std::path::PathBuf> {
        self.active_ws()
            .and_then(|ws| ws.active_terminal())
            .and_then(|id| self.terms.get(&id))
            .map(|e| e.cwd.clone())
    }

    /// The agent command line for an AI-mode prompt: the first installed agent
    /// of the registry, with the prompt as one quoted argument.
    pub(crate) fn ai_command(&mut self, id: i64, prompt: &str) -> Option<String> {
        let ctx = self.shell_context(id);
        let engine = self.completion.engine.clone();
        let binary = self
            .registry
            .agents
            .iter()
            .flat_map(|a| a.binaries.iter())
            .find(|b| engine.is_command(b, &ctx))?
            .clone();
        Some(format!("{binary} '{}'", prompt.replace('\'', "'\\''")))
    }

    /// Publishes each terminal's foreground program for `kill` completions.
    pub(crate) fn publish_processes(&mut self, cx: &gpui::App) {
        let list: Vec<TerminalProcess> = self
            .terms
            .iter()
            .filter_map(|(id, e)| {
                let fg = e.fg.as_ref()?;
                let command = if fg.args.is_empty() {
                    fg.name.clone()
                } else {
                    fg.args.join(" ")
                };
                Some(TerminalProcess {
                    pid: fg.pid,
                    command: command.chars().take(80).collect(),
                    terminal: self.display_name(*id, cx),
                    terminal_id: *id,
                })
            })
            .collect();
        *self
            .completion
            .processes
            .write()
            .unwrap_or_else(|e| e.into_inner()) = list;
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        self.completion.hover = None;
        let text = self.command_input.read(cx).text().to_string();
        let actions = self.completion.actions(&text);
        let items = self.completion.response.items.len();
        let len = items + actions.len();
        if len == 0 {
            return;
        }
        let selected =
            (self.completion.menu.selected as isize + delta).rem_euclid(len as isize) as usize;
        self.completion.menu.selected = selected;
        let target = if selected < items {
            MenuRow::Item(selected)
        } else {
            MenuRow::Action(selected - items)
        };
        let rows = self.completion.rows(&actions);
        if let Some(child) = rows.iter().position(|r| *r == target) {
            // Keep the section header in view above the first row of a section.
            let child = if child > 0 && matches!(rows[child - 1], MenuRow::Header(_)) {
                child - 1
            } else {
                child
            };
            self.completion.scroll.scroll_to_item(child);
            if selected == len - 1 || matches!(target, MenuRow::Action(_)) {
                self.completion.scroll.scroll_to_item(rows.len() - 1);
            }
            if selected == 0 {
                self.completion.scroll.scroll_to_item(0);
            }
        }
        self.request_lazy(cx);
        cx.notify();
    }

    pub(crate) fn close_menu(&mut self, cx: &mut Context<Self>) {
        let was_history = self.completion.menu.history;
        self.completion.menu = MenuState::default();
        self.completion.hover = None;
        if was_history {
            self.composer_changed(cx);
        } else {
            // Restore ghost text now that the menu is gone.
            let response = std::mem::take(&mut self.completion.response);
            self.apply_response(response, cx);
        }
    }

    /// Accept exactly what the composer shows; otherwise keep token completion and menu fallback.
    fn tab(&mut self, cx: &mut Context<Self>) {
        let items = &self.completion.response.items;
        if self.completion.menu.open {
            let selected = self.completion.menu.selected;
            if selected < items.len() {
                self.accept(selected, cx);
            }
            // Tab only edits the draft. Context actions use Enter or their own shortcut.
            return;
        }
        if self.command_input.read(cx).has_ghost() {
            return self.accept_ghost(false, cx);
        }
        let single_with_detail = matches!(items.as_slice(), [item]
            if item.candidate.detail.is_some() && item.candidate.kind != Kind::Directory);
        if items.len() == 1 && self.completion.response.pending == 0 {
            if !single_with_detail {
                return self.accept(0, cx);
            }
            // Keep the draft intact so the user can inspect the sole match
            // before accepting it. All providers have already answered.
            self.completion.menu = MenuState::opened();
            let response = std::mem::take(&mut self.completion.response);
            return self.apply_response(response, cx);
        }
        if !single_with_detail && let Some(prefix) = telarterm_complete::rank::common_prefix(items)
        {
            let range = items[0].replace.clone();
            let typed = self.command_input.read(cx).text().get(range.clone());
            if typed.is_some_and(|t| prefix.len() > t.len() && prefix.starts_with(t)) {
                self.completion.menu = MenuState::opened();
                self.command_input
                    .update(cx, |input, cx| input.replace_range(range, &prefix, cx));
                return;
            }
        }
        self.open_completion_choices(cx);
    }

    fn open_completion_choices(&mut self, cx: &mut Context<Self>) {
        let response = &self.completion.response;
        if response.items.is_empty() && response.pending == 0 {
            return;
        }
        self.completion.menu = MenuState::opened();
        if response.pending == 0 {
            let response = std::mem::take(&mut self.completion.response);
            self.apply_response(response, cx);
        } else {
            // Skip ghost debounce when the menu is explicitly requested.
            self.composer_changed(cx);
        }
    }

    pub(crate) fn accept(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(s) = self.completion.response.items.get(index).cloned() else {
            return;
        };
        let text = self.command_input.read(cx).text().to_string();
        let mut insert = s.candidate.replacement.clone();
        let after = text.get(s.replace.end..).unwrap_or_default();
        if s.candidate.append_space && s.candidate.kind != Kind::History && !after.starts_with(' ')
        {
            insert.push(' ');
        }
        // Keep drilling into directories; anything else completes the token.
        self.completion.menu = if s.candidate.kind == Kind::Directory {
            MenuState {
                detail: !self.completion.menu.open || self.completion.menu.detail,
                ..MenuState::opened()
            }
        } else {
            MenuState::default()
        };
        self.command_input
            .update(cx, |input, cx| input.replace_range(s.replace, &insert, cx));
    }

    fn accept_ghost(&mut self, word: bool, cx: &mut Context<Self>) {
        let Some(ghost) = self.completion.response.ghost.clone() else {
            return;
        };
        let piece = if word { next_word(&ghost) } else { &ghost };
        let end = self.command_input.read(cx).text().len();
        let piece = piece.to_string();
        self.command_input
            .update(cx, |input, cx| input.replace_range(end..end, &piece, cx));
    }

    /// ↑/↓ through recent commands; past the newest restores the draft.
    fn browse(&mut self, delta: isize, cx: &mut Context<Self>) {
        let recent: Vec<String> = self
            .completion
            .engine
            .history()
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .recent(BROWSE_LIMIT)
            .into_iter()
            .map(str::to_string)
            .collect();
        let (next, draft) = match self.completion.browse.take() {
            None if delta > 0 => (0, self.command_input.read(cx).text().to_string()),
            None => return,
            Some((i, draft)) => match i as isize + delta {
                n if n < 0 => {
                    self.command_input
                        .update(cx, |input, cx| input.set_text(&draft, cx));
                    return;
                }
                n => ((n as usize).min(recent.len().saturating_sub(1)), draft),
            },
        };
        let Some(command) = recent.get(next) else {
            return;
        };
        self.completion.browse = Some((next, draft));
        self.completion.keep_browse = true;
        let command = command.clone();
        self.command_input
            .update(cx, |input, cx| input.set_text(&command, cx));
    }
}

/// The next word of a ghost suggestion, with its leading separators.
fn next_word(ghost: &str) -> &str {
    let start = ghost.len() - ghost.trim_start().len();
    let end = ghost[start..]
        .find([' ', '/'])
        .map(|i| start + i + 1)
        .unwrap_or(ghost.len());
    &ghost[..end]
}

#[cfg(test)]
mod tests {
    #[test]
    fn ghost_word_steps() {
        assert_eq!(super::next_word("checkout main"), "checkout ");
        assert_eq!(super::next_word(" main"), " main");
        assert_eq!(super::next_word("rc/lib.rs"), "rc/");
    }
}
