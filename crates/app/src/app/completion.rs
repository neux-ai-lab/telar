//! Composer completions: connects the engine to the composer, each terminal's shell
//! session (integration state file or polled fallback) and persistent history.
//!
//! Every edit starts a new generation: instant providers answer inline, async ones
//! (files, Carapace, agent sessions) run on the background executor and are dropped
//! and cancelled by the next edit. Results of stale generations are ignored.
use super::*;
use crate::input::Decorations;
use gpui::{KeyDownEvent, ScrollHandle};
use std::sync::{Arc, RwLock};
use std::time::SystemTime;
use telarterm_complete::{
    self as complete, AgentSpec, Batch, Cancellation, Engine, EngineConfig, HistoryEntry,
    HistoryIndex, HlKind, Kind, Response, SessionSource, ShellContext, ShellKind,
};

/// While the menu is closed, async results only feed ghost text: wait for a pause.
const GHOST_DEBOUNCE: Duration = Duration::from_millis(90);
const HISTORY_LOAD: usize = 10_000;
const BROWSE_LIMIT: usize = 500;

#[derive(Default)]
pub struct MenuState {
    pub open: bool,
    pub selected: usize,
    /// Ctrl-R: whole-line history instead of token completions.
    pub history: bool,
}

pub struct Completion {
    pub engine: Arc<Engine>,
    generation: u64,
    cancel: Cancellation,
    tasks: Vec<Task<()>>,
    request: Option<Arc<complete::Request>>,
    batches: Vec<Batch>,
    highlights: Vec<(std::ops::Range<usize>, gpui::Hsla)>,
    pub response: Response,
    pub menu: MenuState,
    pub scroll: ScrollHandle,
    /// ↑/↓ history browsing: index into recent commands and the draft to restore.
    browse: Option<(usize, String)>,
    keep_browse: bool,
    /// Submitted commands waiting for their exit status: terminal → (row, command, sent).
    awaiting_exit: HashMap<i64, (i64, String, SystemTime)>,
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
        Self {
            engine: Arc::new(Engine::new(EngineConfig {
                carapace,
                agents,
                history: Some(Arc::new(RwLock::new(index))),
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
        }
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
    }

    pub fn awaiting_exit_remove(&mut self, id: i64) {
        self.awaiting_exit.remove(&id);
    }
}

fn hl_color(kind: HlKind, valid: bool) -> gpui::Hsla {
    use crate::theme::ui;
    crate::theme::c(match kind {
        HlKind::Command if valid => ui::GREEN,
        HlKind::Command => ui::RED,
        HlKind::Flag => ui::BLUE,
        HlKind::String => ui::ORANGE,
        HlKind::Variable => ui::PURPLE,
        HlKind::Operator => ui::MUTED,
        HlKind::Comment => ui::FAINT,
    })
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
        if !std::mem::take(&mut self.completion.keep_browse) {
            self.completion.browse = None;
        }
        let Some(id) = self.active_ws().and_then(|ws| ws.active_terminal()) else {
            return;
        };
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
        self.completion.highlights = engine
            .highlight(&text, &ctx)
            .into_iter()
            .map(|(range, kind, valid)| (range, hl_color(kind, valid)))
            .collect();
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
            menu.open = false;
        }
        menu.selected = menu.selected.min(response.items.len().saturating_sub(1));
        let ghost = (!menu.open)
            .then(|| response.ghost.clone())
            .flatten()
            .map(Into::into);
        self.completion.response = response;
        let decorations = Decorations {
            highlights: self.completion.highlights.clone(),
            ghost,
        };
        self.command_input
            .update(cx, |input, cx| input.set_decorations(decorations, cx));
        cx.notify();
    }

    /// Composer keys handled before the text input. Returns true if consumed.
    pub(crate) fn composer_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        if self.command_input.read(cx).is_composing() {
            return false;
        }
        let ks = &ev.keystroke;
        let m = &ks.modifiers;
        let plain = !m.platform && !m.control && !m.alt && !m.function;
        let open = self.completion.menu.open;
        let has_items = !self.completion.response.items.is_empty();
        let browsing = self.completion.browse.is_some();
        let empty = self.command_input.read(cx).text().is_empty();
        match ks.key.as_str() {
            "tab" if plain && m.shift => {
                if !open {
                    return false;
                }
                self.move_selection(-1, cx);
            }
            "tab" if plain => self.tab(cx),
            "down" if open && plain => self.move_selection(1, cx),
            "up" if open && plain => self.move_selection(-1, cx),
            "n" if open && m.control => self.move_selection(1, cx),
            "p" if open && m.control => self.move_selection(-1, cx),
            "enter" if open && plain && has_items => self.accept(self.completion.menu.selected, cx),
            "escape" if open => self.close_menu(cx),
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
                        open: true,
                        selected: 0,
                        history: true,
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

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = self.completion.response.items.len();
        if len == 0 {
            return;
        }
        let selected = (self.completion.menu.selected as isize + delta).rem_euclid(len as isize);
        self.completion.menu.selected = selected as usize;
        self.completion.scroll.scroll_to_item(selected as usize);
        cx.notify();
    }

    pub(crate) fn close_menu(&mut self, cx: &mut Context<Self>) {
        let was_history = self.completion.menu.history;
        self.completion.menu = MenuState::default();
        if was_history {
            self.composer_changed(cx);
        } else {
            // Restore ghost text now that the menu is gone.
            let response = std::mem::take(&mut self.completion.response);
            self.apply_response(response, cx);
        }
    }

    /// Tab: complete a single match or the common prefix, otherwise open the menu.
    fn tab(&mut self, cx: &mut Context<Self>) {
        let items = &self.completion.response.items;
        if self.completion.menu.open {
            if !items.is_empty() {
                self.accept(self.completion.menu.selected, cx);
            }
            return;
        }
        if items.len() == 1 && self.completion.response.pending == 0 {
            return self.accept(0, cx);
        }
        if let Some(prefix) = telarterm_complete::rank::common_prefix(items) {
            let range = items[0].replace.clone();
            let typed = self.command_input.read(cx).text().get(range.clone());
            if typed.is_some_and(|t| prefix.len() > t.len() && prefix.starts_with(t)) {
                self.completion.menu.open = true;
                self.command_input
                    .update(cx, |input, cx| input.replace_range(range, &prefix, cx));
                return;
            }
        }
        if items.is_empty() && self.completion.response.pending == 0 {
            return;
        }
        self.completion.menu.open = true;
        self.completion.menu.selected = 0;
        // Restart now without the ghost debounce so async results arrive promptly.
        self.composer_changed(cx);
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
        self.completion.menu = MenuState {
            open: s.candidate.kind == Kind::Directory,
            selected: 0,
            history: false,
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
