//! Agent "needs you" inbox: waiting, failed and finished agent turns in one
//! prioritized list.
//!
//! Agent lifecycle transitions (hooks and the screen fallback, the same events
//! that drive notifications) are the source of truth. Each terminal keeps at
//! most one item: a newer event from the same terminal replaces older ones, so
//! the inbox shows what each session needs now rather than its history.
//!
//! An item is handled when the user marks it, opens a finished or failed one,
//! or the live agent leaves the state it reported (a question was answered in
//! the terminal, a new prompt started...). Handled items are kept for a while
//! so a late echo of the same event (hooks and the screen fallback can both
//! report one change) does not bring it back, and the list survives restarts.
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::*;

/// Store key of the persisted inbox (JSON).
const STORE_KEY: &str = "agent_inbox.v1";
/// Items kept, handled ones dropped first.
const MAX_ITEMS: usize = 100;
/// Items older than this are dropped, handled or not.
const MAX_AGE_MS: u64 = 7 * 24 * 3600 * 1000;
/// Hooks and the screen fallback can report one change a few seconds apart.
const ECHO_MS: u64 = 10_000;
const PREVIEW_CHARS: usize = 160;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum InboxKind {
    /// The agent asked a question or needs a permission.
    Waiting,
    /// The agent stopped on an error.
    Error,
    /// The agent finished a turn.
    Done,
}

impl InboxKind {
    pub fn from_state(state: AgentState) -> Option<Self> {
        match state {
            AgentState::Waiting => Some(Self::Waiting),
            AgentState::Error => Some(Self::Error),
            AgentState::Done => Some(Self::Done),
            AgentState::Idle | AgentState::Running => None,
        }
    }

    pub fn state(self) -> AgentState {
        match self {
            Self::Waiting => AgentState::Waiting,
            Self::Error => AgentState::Error,
            Self::Done => AgentState::Done,
        }
    }

    /// Sort order: questions first, then blockers, then completed work.
    fn rank(self) -> u8 {
        match self {
            Self::Waiting => 0,
            Self::Error => 1,
            Self::Done => 2,
        }
    }

    /// Group heading in the inbox.
    pub fn heading(self) -> &'static str {
        match self {
            Self::Waiting => "Needs input",
            Self::Error => "Failed",
            Self::Done => "Finished",
        }
    }

    fn default_preview(self) -> &'static str {
        match self {
            Self::Waiting => "Waiting for a reply or permission.",
            Self::Error => "The agent reported an error.",
            Self::Done => "Turn complete.",
        }
    }
}

/// One agent lifecycle event as observed by the app.
#[derive(Clone, Debug, PartialEq)]
pub struct InboxEvent {
    pub terminal: i64,
    pub workspace: Option<i64>,
    pub session: Option<String>,
    pub agent_id: Option<String>,
    pub agent: String,
    pub kind: InboxKind,
    /// Unix time of the event, in milliseconds.
    pub at: u64,
    pub workspace_name: Option<String>,
    pub worktree: Option<String>,
    pub preview: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InboxItem {
    pub terminal: i64,
    #[serde(default)]
    pub workspace: Option<i64>,
    #[serde(default)]
    pub session: Option<String>,
    #[serde(default)]
    pub agent_id: Option<String>,
    pub agent: String,
    pub kind: InboxKind,
    /// Unix time of the event, in milliseconds.
    pub at: u64,
    #[serde(default)]
    pub workspace_name: Option<String>,
    #[serde(default)]
    pub worktree: Option<String>,
    #[serde(default)]
    pub preview: Option<String>,
    #[serde(default)]
    pub handled: bool,
}

impl InboxItem {
    /// Identity of one event: terminal, agent session, state and event time.
    /// A new transition gets a new key, so it shows again after the previous
    /// one was handled.
    pub fn key(&self) -> String {
        format!(
            "{}:{}:{:?}:{}",
            self.terminal,
            self.session.as_deref().unwrap_or("-"),
            self.kind,
            self.at
        )
    }

    fn from_event(ev: InboxEvent) -> Self {
        Self {
            terminal: ev.terminal,
            workspace: ev.workspace,
            session: ev.session,
            agent_id: ev.agent_id,
            agent: ev.agent,
            kind: ev.kind,
            at: ev.at,
            workspace_name: ev.workspace_name,
            worktree: ev.worktree,
            preview: ev.preview,
            handled: false,
        }
    }
}

/// Inbox model: pure, persisted as JSON in the workspace store.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Inbox {
    items: Vec<InboxItem>,
}

impl Inbox {
    pub fn decode(json: &str) -> serde_json::Result<Self> {
        serde_json::from_str(json)
    }

    pub fn encode(&self) -> serde_json::Result<String> {
        serde_json::to_string(self)
    }

    /// Records an event. Returns whether the inbox changed.
    pub fn ingest(&mut self, ev: InboxEvent) -> bool {
        let previous = self.items.iter().position(|i| i.terminal == ev.terminal);
        if let Some(index) = previous {
            let item = &mut self.items[index];
            if item.kind == ev.kind && item.session == ev.session {
                if !item.handled {
                    // The same open event reported again: keep its time, refresh the text.
                    let before = item.clone();
                    if ev.preview.is_some() {
                        item.preview = ev.preview;
                    }
                    item.agent = ev.agent;
                    item.agent_id = ev.agent_id.or(item.agent_id.take());
                    item.workspace = ev.workspace.or(item.workspace);
                    item.workspace_name = ev.workspace_name.or(item.workspace_name.take());
                    item.worktree = ev.worktree.or(item.worktree.take());
                    return *item != before;
                }
                if ev.at.saturating_sub(item.at) < ECHO_MS {
                    // A late echo of an event the user already handled.
                    return false;
                }
            }
        }
        // A newer event supersedes whatever this terminal reported before.
        self.items.retain(|i| i.terminal != ev.terminal);
        let at = ev.at;
        self.items.push(InboxItem::from_event(ev));
        self.prune(at);
        true
    }

    /// The live agent of `terminal` is in `live`: open items it has moved past
    /// (answered, acknowledged, new turn) become handled.
    pub fn resolve(&mut self, terminal: i64, live: AgentState) -> bool {
        let mut changed = false;
        for item in &mut self.items {
            if item.terminal == terminal && !item.handled && item.kind.state() != live {
                item.handled = true;
                changed = true;
            }
        }
        changed
    }

    pub fn mark_handled(&mut self, key: &str) -> bool {
        match self.items.iter_mut().find(|i| !i.handled && i.key() == key) {
            Some(item) => {
                item.handled = true;
                true
            }
            None => false,
        }
    }

    pub fn mark_all_handled(&mut self) -> bool {
        let mut changed = false;
        for item in self.items.iter_mut().filter(|i| !i.handled) {
            item.handled = true;
            changed = true;
        }
        changed
    }

    /// Open items, most urgent first: waiting, then failed, then finished;
    /// newest first within a group.
    pub fn open_items(&self) -> Vec<&InboxItem> {
        let mut open: Vec<&InboxItem> = self.items.iter().filter(|i| !i.handled).collect();
        open.sort_by(|a, b| {
            a.kind
                .rank()
                .cmp(&b.kind.rank())
                .then(b.at.cmp(&a.at))
                .then(a.terminal.cmp(&b.terminal))
        });
        open
    }

    pub fn open_count(&self) -> usize {
        self.items.iter().filter(|i| !i.handled).count()
    }

    pub fn get(&self, key: &str) -> Option<&InboxItem> {
        self.items.iter().find(|i| i.key() == key)
    }

    /// Drops items older than a week, then the oldest ones (handled first)
    /// beyond the cap.
    pub fn prune(&mut self, now: u64) -> bool {
        let before = self.items.len();
        self.items
            .retain(|i| now.saturating_sub(i.at) <= MAX_AGE_MS);
        if self.items.len() > MAX_ITEMS {
            // Oldest handled first, then oldest open.
            self.items
                .sort_by(|a, b| b.handled.cmp(&a.handled).then(a.at.cmp(&b.at)));
            let excess = self.items.len() - MAX_ITEMS;
            self.items.drain(..excess);
            self.items.sort_by_key(|i| i.at);
        }
        self.items.len() != before
    }
}

/// Inbox model plus whether the right panel shows it.
pub struct InboxState {
    pub inbox: Inbox,
    /// The inbox menu under its toolbar button is showing.
    pub menu_open: bool,
    /// When a click outside last closed the menu: that same click may land on
    /// the button, which must then not reopen it.
    pub menu_closed_at: Option<std::time::Instant>,
}

impl InboxState {
    pub fn load(store: &Store) -> Self {
        let mut inbox = store
            .get(STORE_KEY)
            .and_then(|json| match Inbox::decode(&json) {
                Ok(inbox) => Some(inbox),
                Err(err) => {
                    eprintln!("telar: could not read the agent inbox: {err}");
                    None
                }
            })
            .unwrap_or_default();
        inbox.prune(now_ms());
        Self {
            inbox,
            menu_open: false,
            menu_closed_at: None,
        }
    }
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// "just now", "4m ago", "2h ago", "3d ago".
pub fn ago(at: u64, now: u64) -> String {
    let secs = now.saturating_sub(at) / 1000;
    match secs {
        0..60 => "just now".into(),
        60..3600 => format!("{}m ago", secs / 60),
        3600..86_400 => format!("{}h ago", secs / 3600),
        _ => format!("{}d ago", secs / 86_400),
    }
}

fn short_preview(text: &str) -> Option<String> {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty())?;
    let mut short: String = line
        .chars()
        .filter(|c| !c.is_control())
        .take(PREVIEW_CHARS)
        .collect();
    if line.chars().count() > PREVIEW_CHARS {
        short.push('…');
    }
    Some(short)
}

impl Telar {
    /// Records an agent transition (hooks or screen fallback) in the inbox.
    pub(crate) fn inbox_record(&mut self, id: i64, to: AgentState) {
        let Some(event) = self.inbox_event(id, to) else {
            return;
        };
        if self.inbox.inbox.ingest(event) {
            self.save_inbox();
        }
    }

    /// After a scan: records the screen-fallback transitions, then marks items
    /// handled whose live agent has moved on.
    pub(crate) fn inbox_scan(&mut self, transitions: &[(i64, AgentState, AgentState)]) {
        for &(id, _, to) in transitions {
            self.inbox_record(id, to);
        }
        // Only terminals that run an agent right now: after a relaunch every
        // tracker starts idle, which says nothing about saved items.
        let live: Vec<(i64, AgentState)> = self
            .terms
            .iter()
            .filter(|(_, e)| e.tracker.agent_id.is_some())
            .map(|(id, e)| (*id, e.tracker.state))
            .collect();
        let mut changed = false;
        for (id, state) in live {
            changed |= self.inbox.inbox.resolve(id, state);
        }
        if changed {
            self.save_inbox();
        }
    }

    fn inbox_event(&self, id: i64, to: AgentState) -> Option<InboxEvent> {
        let kind = InboxKind::from_state(to)?;
        let entry = self.terms.get(&id)?;
        let ws = self.workspaces.iter().find(|w| w.terminals.contains(&id));
        let session = entry
            .tracker
            .session_id()
            .map(str::to_owned)
            .or_else(|| entry.rec.recent_session.clone());
        Some(InboxEvent {
            terminal: id,
            workspace: ws.map(|w| w.rec.id),
            session,
            agent_id: entry.tracker.agent_id.clone(),
            agent: entry.agent_name(&self.registry).unwrap_or("Agent").into(),
            kind,
            at: now_ms(),
            workspace_name: ws.map(|w| w.rec.name.clone()),
            worktree: self.inbox_worktree(id),
            preview: entry
                .tracker
                .detail
                .as_deref()
                .and_then(short_preview)
                .or_else(|| Some(kind.default_preview().into())),
        })
    }

    /// Branch label of the worktree a terminal is in (background Git cache).
    pub(crate) fn inbox_worktree(&self, id: i64) -> Option<String> {
        let entry = self.terms.get(&id)?;
        let repo = self.repo_of.get(&entry.cwd)?.as_ref()?;
        self.repos
            .get(repo)?
            .iter()
            .filter(|w| entry.cwd.starts_with(&w.path))
            .max_by_key(|w| w.path.as_os_str().len())
            .map(Worktree::label)
    }

    fn save_inbox(&mut self) {
        let saved = self
            .inbox
            .inbox
            .encode()
            .map_err(anyhow::Error::from)
            .and_then(|json| self.store.set(STORE_KEY, &json));
        if let Err(err) = saved {
            eprintln!("telar: could not save the agent inbox: {err}");
        }
    }

    /// Whether the item's terminal can still be shown: it runs now, or its
    /// workspace is open but not loaded yet (after a relaunch).
    pub(crate) fn inbox_target_live(&self, item: &InboxItem) -> bool {
        self.terms.contains_key(&item.terminal)
            || item
                .workspace
                .is_some_and(|ws| self.workspaces.iter().any(|w| w.rec.id == ws && !w.loaded))
    }

    /// Focuses the item's terminal. Opening a finished or failed item handles
    /// it; a question stays open until the agent moves on.
    pub(crate) fn open_inbox_item(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = self.inbox.inbox.get(key).cloned() else {
            return;
        };
        if !self.terms.contains_key(&item.terminal)
            && let Some(idx) = item.workspace.and_then(|ws| {
                self.workspaces
                    .iter()
                    .position(|w| w.rec.id == ws && !w.loaded)
            })
        {
            self.activate_workspace(idx, window, cx);
        }
        if !self.terms.contains_key(&item.terminal) {
            self.banner = Some((true, "That terminal was closed".into()));
            if self.inbox.inbox.mark_handled(key) {
                self.save_inbox();
            }
            cx.notify();
            return;
        }
        if item.kind != InboxKind::Waiting && self.inbox.inbox.mark_handled(key) {
            self.save_inbox();
        }
        self.show_terminal(item.terminal, window, cx);
    }

    pub(crate) fn mark_inbox_handled(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.inbox.inbox.mark_handled(key) {
            self.save_inbox();
        }
        cx.notify();
    }

    pub(crate) fn mark_inbox_all_handled(&mut self, cx: &mut Context<Self>) {
        if self.inbox.inbox.mark_all_handled() {
            self.save_inbox();
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: u64 = 1_800_000_000_000;

    fn ev(terminal: i64, kind: InboxKind, at: u64) -> InboxEvent {
        InboxEvent {
            terminal,
            workspace: Some(1),
            session: Some("s1".into()),
            agent_id: Some("claude".into()),
            agent: "Claude Code".into(),
            kind,
            at,
            workspace_name: Some("web".into()),
            worktree: Some("main".into()),
            preview: Some("Allow Bash?".into()),
        }
    }

    fn kinds(inbox: &Inbox) -> Vec<(i64, InboxKind)> {
        inbox
            .open_items()
            .iter()
            .map(|i| (i.terminal, i.kind))
            .collect()
    }

    #[test]
    fn orders_waiting_then_errors_then_done_newest_first() {
        let mut inbox = Inbox::default();
        inbox.ingest(ev(1, InboxKind::Done, T0));
        inbox.ingest(ev(2, InboxKind::Waiting, T0 + 1));
        inbox.ingest(ev(3, InboxKind::Error, T0 + 2));
        inbox.ingest(ev(4, InboxKind::Done, T0 + 3));
        inbox.ingest(ev(5, InboxKind::Waiting, T0 + 4));
        assert_eq!(
            kinds(&inbox),
            vec![
                (5, InboxKind::Waiting),
                (2, InboxKind::Waiting),
                (3, InboxKind::Error),
                (4, InboxKind::Done),
                (1, InboxKind::Done),
            ]
        );
        assert_eq!(inbox.open_count(), 5);
    }

    #[test]
    fn repeated_event_keeps_one_item_and_its_time() {
        let mut inbox = Inbox::default();
        assert!(inbox.ingest(ev(1, InboxKind::Waiting, T0)));
        let mut again = ev(1, InboxKind::Waiting, T0 + 3_000);
        again.preview = Some("Allow Edit?".into());
        assert!(inbox.ingest(again));
        let open = inbox.open_items();
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].at, T0);
        assert_eq!(open[0].preview.as_deref(), Some("Allow Edit?"));
        // Identical report: nothing changes.
        let mut same = ev(1, InboxKind::Waiting, T0 + 4_000);
        same.preview = Some("Allow Edit?".into());
        assert!(!inbox.ingest(same));
    }

    #[test]
    fn newer_event_from_a_terminal_replaces_the_stale_one() {
        let mut inbox = Inbox::default();
        inbox.ingest(ev(1, InboxKind::Waiting, T0));
        inbox.ingest(ev(1, InboxKind::Done, T0 + 60_000));
        assert_eq!(kinds(&inbox), vec![(1, InboxKind::Done)]);
        // A new agent session in the same terminal also supersedes.
        let mut next = ev(1, InboxKind::Done, T0 + 120_000);
        next.session = Some("s2".into());
        inbox.ingest(next);
        let open = inbox.open_items();
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].session.as_deref(), Some("s2"));
    }

    #[test]
    fn handled_items_ignore_echoes_but_new_transitions_reappear() {
        let mut inbox = Inbox::default();
        inbox.ingest(ev(1, InboxKind::Done, T0));
        let key = inbox.open_items()[0].key();
        assert!(inbox.mark_handled(&key));
        assert!(!inbox.mark_handled(&key));
        assert_eq!(inbox.open_count(), 0);
        // Screen fallback reports the same change a moment later.
        assert!(!inbox.ingest(ev(1, InboxKind::Done, T0 + 2_000)));
        assert_eq!(inbox.open_count(), 0);
        // A later turn finishing is a new event with a new key.
        assert!(inbox.ingest(ev(1, InboxKind::Done, T0 + 90_000)));
        let open = inbox.open_items();
        assert_eq!(open.len(), 1);
        assert_ne!(open[0].key(), key);
    }

    #[test]
    fn live_agent_moving_on_resolves_open_items() {
        let mut inbox = Inbox::default();
        inbox.ingest(ev(1, InboxKind::Waiting, T0));
        inbox.ingest(ev(2, InboxKind::Done, T0));
        // Still waiting: stays open.
        assert!(!inbox.resolve(1, AgentState::Waiting));
        // Answered in the terminal: the agent runs again.
        assert!(inbox.resolve(1, AgentState::Running));
        // Finished work acknowledged by looking at the terminal.
        assert!(inbox.resolve(2, AgentState::Idle));
        assert_eq!(inbox.open_count(), 0);
    }

    #[test]
    fn mark_all_handled_empties_the_open_list() {
        let mut inbox = Inbox::default();
        inbox.ingest(ev(1, InboxKind::Waiting, T0));
        inbox.ingest(ev(2, InboxKind::Error, T0));
        assert!(inbox.mark_all_handled());
        assert!(!inbox.mark_all_handled());
        assert!(inbox.open_items().is_empty());
    }

    #[test]
    fn prunes_old_items_and_caps_handled_first() {
        let mut inbox = Inbox::default();
        inbox.ingest(ev(1, InboxKind::Done, T0));
        assert!(inbox.prune(T0 + MAX_AGE_MS + 1));
        assert_eq!(inbox.open_count(), 0);

        let mut inbox = Inbox::default();
        for t in 0..MAX_ITEMS as i64 {
            inbox.ingest(ev(t, InboxKind::Done, T0 + t as u64));
        }
        let oldest = inbox.open_items().last().unwrap().key();
        // Handle a recent one; it goes first when the cap is exceeded.
        let recent = inbox.open_items()[0].key();
        inbox.mark_handled(&recent);
        inbox.ingest(ev(10_000, InboxKind::Waiting, T0 + 10_000));
        assert!(inbox.get(&recent).is_none());
        assert!(inbox.get(&oldest).is_some());
        assert_eq!(inbox.open_count(), MAX_ITEMS);
    }

    #[test]
    fn round_trips_through_json_with_handled_state() {
        let mut inbox = Inbox::default();
        inbox.ingest(ev(1, InboxKind::Waiting, T0));
        inbox.ingest(ev(2, InboxKind::Done, T0));
        let key = inbox.get_key_for(2);
        inbox.mark_handled(&key);
        let restored = Inbox::decode(&inbox.encode().unwrap()).unwrap();
        assert_eq!(restored, inbox);
        assert_eq!(restored.open_count(), 1);
        // Older saves without optional fields still load.
        let legacy = r#"{"items":[{"terminal":3,"agent":"Codex","kind":"Error","at":5}]}"#;
        let legacy = Inbox::decode(legacy).unwrap();
        assert_eq!(kinds(&legacy), vec![(3, InboxKind::Error)]);
    }

    #[test]
    fn previews_and_times_are_short() {
        assert_eq!(
            short_preview("\n  Allow Bash?\nmore"),
            Some("Allow Bash?".into())
        );
        assert_eq!(short_preview("   \n"), None);
        let long = "x".repeat(400);
        assert_eq!(
            short_preview(&long).unwrap().chars().count(),
            PREVIEW_CHARS + 1
        );
        assert_eq!(ago(T0, T0 + 5_000), "just now");
        assert_eq!(ago(T0, T0 + 4 * 60_000), "4m ago");
        assert_eq!(ago(T0, T0 + 2 * 3_600_000), "2h ago");
        assert_eq!(ago(T0, T0 + 3 * 86_400_000), "3d ago");
        assert_eq!(ago(T0 + 1, T0), "just now");
    }

    impl Inbox {
        fn get_key_for(&self, terminal: i64) -> String {
            self.items
                .iter()
                .find(|i| i.terminal == terminal)
                .unwrap()
                .key()
        }
    }
}
