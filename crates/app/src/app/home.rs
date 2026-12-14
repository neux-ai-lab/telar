//! Home tab: start a chat with an agent CLI in a workspace, and resume past
//! chats. A chat is a terminal running the agent; Home remembers which agent
//! ran where and the session id it can be resumed from.
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use gpui::{
    FocusHandle, PathPromptOptions, ScrollHandle, ScrollStrategy, Subscription,
    UniformListScrollHandle,
};
use telarterm_agents::AgentDef;
use telarterm_agents::history::PastSession;
use telarterm_agents::launch::{self, Availability};
use telarterm_workspace::ConversationRecord;

use super::*;

/// Workspace for chats started without one (cwd `~`), created on first use.
pub(crate) const CHATS_WORKSPACE: &str = "Chats";
const CHATS_KEY: &str = "home.chats_workspace";
const AGENT_KEY: &str = "home.agent";
/// Conversations loaded for the history list.
const HISTORY: usize = 300;
const TITLE_MAX: usize = 80;
/// How often, and for how long, Home looks for the session id of an agent
/// that reports none through a hook.
const DISCOVER_EVERY: Duration = Duration::from_secs(3);
const DISCOVER_FOR: Duration = Duration::from_secs(120);
/// An agent that has not shown up in its terminal by then never started.
const START_GRACE: Duration = Duration::from_secs(30);
/// Sessions read per agent from its own history, and how often.
const PAST_PER_AGENT: usize = 60;
const PAST_REFRESH: Duration = Duration::from_secs(30);

/// Where the next chat runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum HomeTarget {
    /// An open workspace (by id), in its current folder.
    Workspace(i64),
    /// A folder picked with "Open folder…": a new workspace named after it.
    Folder(PathBuf),
    /// No workspace: the shared Chats workspace, in `~`.
    ChatOnly,
}

/// The composer's dropdowns; at most one is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HomeMenu {
    Workspace,
    Agent,
}

/// An agent the Home tab can start, and whether it can run here.
#[derive(Clone, Debug)]
pub(crate) struct HomeAgent {
    pub id: String,
    pub availability: Availability,
    pub binary: Option<PathBuf>,
}

/// A chat running in a terminal of this session.
struct Link {
    terminal: i64,
    since: Instant,
    /// The agent was seen running in the terminal at least once.
    seen: bool,
}

pub(crate) struct Home {
    pub open: bool,
    pub focus: FocusHandle,
    pub draft: Entity<TextInput>,
    pub search: Entity<TextInput>,
    pub target: HomeTarget,
    pub agent: Option<String>,
    pub menu: Option<HomeMenu>,
    pub conversations: Vec<ConversationRecord>,
    /// Detected agents, in registry order; None until the first check ends.
    pub agents: Option<Vec<HomeAgent>>,
    /// Folder of workspaces whose terminals are not loaded yet.
    pub ws_dirs: HashMap<i64, PathBuf>,
    pub scroll: ScrollHandle,
    pub history_scroll: UniformListScrollHandle,
    /// Sessions the agent CLIs saved on disk (agent id, session), newest first.
    pub past: Vec<(String, PastSession)>,
    past_read: Option<Instant>,
    links: HashMap<i64, Link>,
    _subs: Vec<Subscription>,
}

/// Folders of the open workspaces (see `Telar::workspace_for_dir`).
struct WorkspaceDirs<'a> {
    home: PathBuf,
    list: Vec<(i64, Vec<&'a Path>)>,
}

impl WorkspaceDirs<'_> {
    /// The workspace with a terminal in `dir`, else in a parent of it (other
    /// than the home folder).
    fn find(&self, dir: &Path) -> Option<i64> {
        let exact = self.list.iter().find(|(_, dirs)| dirs.contains(&dir));
        exact
            .or_else(|| {
                self.list.iter().find(|(_, dirs)| {
                    dirs.iter()
                        .any(|d| *d != self.home.as_path() && dir.starts_with(d))
                })
            })
            .map(|(id, _)| *id)
    }
}

/// A row of the Home history: a chat Home saved, or a session an agent CLI
/// saved on its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum HistoryKey {
    Saved(i64),
    Past { agent: String, session: String },
}

pub(crate) struct HistoryEntry<'a> {
    pub key: HistoryKey,
    pub title: &'a str,
    pub agent: &'a str,
    pub workspace: Option<i64>,
    pub cwd: &'a Path,
    pub session: Option<&'a str>,
    pub status: &'a str,
    pub updated: i64,
}

impl Home {
    pub(crate) fn new(store: &Store, window: &mut Window, cx: &mut Context<Telar>) -> Self {
        let draft = cx.new(|cx| TextInput::new("Ask an agent…", "", cx));
        let search = cx.new(|cx| TextInput::new("Search conversations", "", cx));
        let subs = vec![
            cx.subscribe_in(
                &draft,
                window,
                |this, _, ev: &InputEvent, window, cx| match ev {
                    InputEvent::Submit(text) => {
                        let text = text.clone();
                        this.home_send(&text, window, cx)
                    }
                    InputEvent::Cancel => this.close_home_menu(cx),
                    InputEvent::Changed | InputEvent::PasteRequest => cx.notify(),
                },
            ),
            cx.subscribe_in(&search, window, |this, search, ev: &InputEvent, _, cx| {
                if let InputEvent::Cancel = ev {
                    search.update(cx, |input, cx| input.clear(cx));
                }
                // New results start at the top.
                this.home
                    .history_scroll
                    .scroll_to_item(0, ScrollStrategy::Top);
                this.home.menu = None;
                cx.notify();
            }),
        ];
        let mut conversations = store.conversations(HISTORY).unwrap_or_else(|err| {
            eprintln!("telar: could not load conversations: {err}");
            Vec::new()
        });
        // Nothing runs yet after a restart: a chat that was starting or
        // working when Telar quit is no longer doing so.
        for conv in &mut conversations {
            if matches!(conv.status.as_str(), "starting" | "running") {
                conv.status = "ended".into();
            }
        }
        Self {
            open: false,
            focus: cx.focus_handle(),
            draft,
            search,
            target: HomeTarget::ChatOnly,
            agent: store.get(AGENT_KEY),
            menu: None,
            conversations,
            agents: None,
            ws_dirs: HashMap::new(),
            scroll: ScrollHandle::new(),
            history_scroll: UniformListScrollHandle::new(),
            past: Vec::new(),
            past_read: None,
            links: HashMap::new(),
            _subs: subs,
        }
    }

    pub(crate) fn agent_status(&self, id: &str) -> Option<Availability> {
        self.agents
            .as_ref()?
            .iter()
            .find(|a| a.id == id)
            .map(|a| a.availability)
    }

    /// The conversation is running in a terminal of this session.
    pub(crate) fn live_terminal(&self, conversation: i64) -> Option<i64> {
        self.links.get(&conversation).map(|l| l.terminal)
    }
}

pub(crate) fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// A history title from the first message: one line, at most `TITLE_MAX` chars.
pub(crate) fn title_from(prompt: &str) -> String {
    let line: String = prompt.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= TITLE_MAX {
        return line;
    }
    let cut: String = line.chars().take(TITLE_MAX - 1).collect();
    format!("{}…", cut.trim_end())
}

/// History groups by local calendar day.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Bucket {
    Today,
    Yesterday,
    Week,
    Older,
}

impl Bucket {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Today => "Today",
            Self::Yesterday => "Yesterday",
            Self::Week => "Previous 7 days",
            Self::Older => "Older",
        }
    }
}

/// `ts` and `now` are Unix seconds; `offset` is the local UTC offset.
pub(crate) fn bucket(ts: i64, now: i64, offset: i64) -> Bucket {
    let day = |t: i64| (t + offset).div_euclid(86_400);
    match day(now) - day(ts) {
        ..=0 => Bucket::Today,
        1 => Bucket::Yesterday,
        2..=7 => Bucket::Week,
        _ => Bucket::Older,
    }
}

pub(crate) fn ago(ts: i64, now: i64) -> String {
    let s = (now - ts).max(0);
    match s {
        0..60 => "just now".into(),
        60..3_600 => format!("{}m ago", s / 60),
        3_600..86_400 => format!("{}h ago", s / 3_600),
        86_400..604_800 => format!("{}d ago", s / 86_400),
        _ => format!("{}w ago", s / 604_800),
    }
}

/// Local date and time, e.g. "Dec 14, 17:24" (with the year when it is
/// not the current one).
pub(crate) fn local_datetime(ts: i64, now: i64, offset: i64) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    // Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
    let civil = |t: i64| {
        let days = (t + offset).div_euclid(86_400) + 719_468;
        let era = days.div_euclid(146_097);
        let doe = days - era * 146_097;
        let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = doy - (153 * mp + 2) / 5 + 1;
        let month = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = yoe + era * 400 + i64::from(month <= 2);
        (year, month, day)
    };
    let (year, month, day) = civil(ts);
    let secs = (ts + offset).rem_euclid(86_400);
    let time = format!("{:02}:{:02}", secs / 3_600, secs % 3_600 / 60);
    let month = MONTHS[(month - 1) as usize];
    if year == civil(now).0 {
        format!("{month} {day}, {time}")
    } else {
        format!("{month} {day} {year}, {time}")
    }
}

/// "Good morning" / "Good afternoon" / "Good evening" at local time.
pub(crate) fn greeting(now: i64, offset: i64) -> &'static str {
    match (now + offset).rem_euclid(86_400) / 3_600 {
        5..12 => "Good morning",
        12..18 => "Good afternoon",
        _ => "Good evening",
    }
}

/// Enough of a session id to tell sessions apart.
pub(crate) fn short_session(id: &str) -> String {
    let id = id.trim();
    let prefix = id.find('_').map(|i| i + 1).unwrap_or(0);
    let shown: String = id.chars().take(prefix + 8).collect();
    if shown.len() < id.len() {
        format!("{shown}…")
    } else {
        shown
    }
}

/// Status stored for a conversation, from its terminal's agent state.
fn status_of(state: AgentState) -> &'static str {
    match state {
        AgentState::Idle => "idle",
        AgentState::Running => "running",
        AgentState::Waiting => "waiting",
        AgentState::Done => "done",
        AgentState::Error => "error",
    }
}

pub(crate) fn status_label(status: &str) -> &'static str {
    match status {
        "starting" => "Starting",
        "running" => "Working",
        "waiting" => "Waiting for your reply",
        "done" => "Completed",
        "idle" => "Idle",
        "error" => "Error",
        "saved" => "Saved session",
        _ => "Ended",
    }
}

pub(crate) fn status_state(status: &str) -> Option<AgentState> {
    match status {
        "running" | "starting" => Some(AgentState::Running),
        "waiting" => Some(AgentState::Waiting),
        "done" => Some(AgentState::Done),
        "idle" => Some(AgentState::Idle),
        "error" => Some(AgentState::Error),
        _ => None,
    }
}

/// Why a conversation cannot be resumed, if it cannot.
pub(crate) enum Blocked {
    NoSession,
    NotInstalled,
    SignIn,
    NoResume,
    /// Agent detection has not finished yet.
    Checking,
}

impl Blocked {
    pub(crate) fn reason(&self, agent: &str) -> String {
        match self {
            Self::NoSession => "No session id was recorded".into(),
            Self::NotInstalled => format!("{agent} is not installed"),
            Self::SignIn => format!("Sign in to {agent} first"),
            Self::NoResume => format!("{agent} cannot resume sessions"),
            Self::Checking => "Checking agents…".into(),
        }
    }
}

impl Telar {
    pub(crate) fn home_open(&self) -> bool {
        self.home.open
    }

    pub(crate) fn open_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal.is_some() || self.show_hook_picker || self.settings_panel.is_some() {
            return;
        }
        if self.show_commands {
            self.close_commands(window, cx);
        }
        self.dashboard = None;
        self.workspace_menu = None;
        self.show_workspace_menu = false;
        self.show_color_menu = false;
        self.tree_menu = None;
        self.home.open = true;
        self.home.menu = None;
        if let HomeTarget::Workspace(id) = self.home.target
            && !self.workspaces.iter().any(|w| w.rec.id == id)
        {
            self.home.target = HomeTarget::ChatOnly;
        }
        if self.home.target == HomeTarget::ChatOnly
            && let Some(ws) = self.active_ws()
            && ws.rec.name != CHATS_WORKSPACE
        {
            self.home.target = HomeTarget::Workspace(ws.rec.id);
        }
        self.refresh_home_dirs();
        self.refresh_home_agents(cx);
        self.home_sync();
        self.sync_home_placeholder(cx);
        let draft = self.home.draft.read(cx).focus_handle(cx);
        window.focus(&draft);
        cx.notify();
    }

    pub(crate) fn close_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.home.open {
            self.home.open = false;
            self.home.menu = None;
            self.focus_active_pane(window, cx);
            cx.notify();
        }
    }

    pub(crate) fn focus_home_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.home.menu = None;
        let draft = self.home.draft.read(cx).focus_handle(cx);
        window.focus(&draft);
        cx.notify();
    }

    /// The composer's placeholder names the selected agent.
    fn sync_home_placeholder(&mut self, cx: &mut Context<Self>) {
        let text = match self.home_agent() {
            Some(agent) => format!("Ask {}… Use @ for files and / for commands", agent.name),
            None => "Ask an agent…".into(),
        };
        self.home
            .draft
            .update(cx, |input, cx| input.set_placeholder(text, cx));
    }

    pub(crate) fn toggle_home_menu(&mut self, menu: HomeMenu, cx: &mut Context<Self>) {
        self.home.menu = (self.home.menu != Some(menu)).then_some(menu);
        if menu == HomeMenu::Workspace {
            self.refresh_home_dirs();
        }
        cx.notify();
    }

    pub(crate) fn close_home_menu(&mut self, cx: &mut Context<Self>) {
        if self.home.menu.take().is_some() {
            cx.notify();
        }
    }

    pub(crate) fn set_home_target(&mut self, target: HomeTarget, cx: &mut Context<Self>) {
        self.home.target = target;
        self.home.menu = None;
        cx.notify();
    }

    pub(crate) fn set_home_agent(&mut self, id: &str, cx: &mut Context<Self>) {
        self.home.agent = Some(id.to_owned());
        self.home.menu = None;
        if let Err(err) = self.store.set(AGENT_KEY, id) {
            eprintln!("telar: could not save the Home agent: {err}");
        }
        self.sync_home_placeholder(cx);
        cx.notify();
    }

    /// Picks a folder for the next chat.
    pub(crate) fn home_pick_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.home.menu = None;
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Chat in this folder".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |t, cx| t.set_home_target(HomeTarget::Folder(path), cx));
        })
        .detach();
        cx.notify();
    }

    /// The selected agent, else the first one that is ready.
    pub(crate) fn home_agent(&self) -> Option<&AgentDef> {
        let ready = |id: &str| self.home.agent_status(id) == Some(Availability::Ready);
        self.home
            .agent
            .as_deref()
            .and_then(|id| self.registry.get(id))
            .filter(|a| a.can_launch())
            .filter(|a| self.home.agents.is_none() || ready(&a.id))
            .or_else(|| {
                self.registry
                    .agents
                    .iter()
                    .find(|a| a.can_launch() && ready(&a.id))
            })
    }

    /// Agents the Home tab can start, in registry order.
    pub(crate) fn home_launchable(&self) -> impl Iterator<Item = &AgentDef> {
        self.registry.agents.iter().filter(|a| a.can_launch())
    }

    /// Checks off the UI thread which agents are installed and signed in.
    fn refresh_home_agents(&mut self, cx: &mut Context<Self>) {
        let dirs = self.agent_search_dirs();
        let agents: Vec<AgentDef> = self.home_launchable().cloned().collect();
        let home = dirs::home_dir().unwrap_or_default();
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_executor()
                .spawn(async move {
                    agents
                        .iter()
                        .map(|agent| {
                            let binary = launch::find_binary(&agent.binaries, &dirs);
                            let availability =
                                launch::availability(agent, binary.as_deref(), &home, |name| {
                                    std::env::var(name).ok()
                                });
                            HomeAgent {
                                id: agent.id.clone(),
                                availability,
                                binary,
                            }
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = this.update(cx, |t, cx| {
                t.home.agents = Some(found);
                t.sync_home_placeholder(cx);
                cx.notify();
            });
        })
        .detach();
        self.refresh_home_past(cx);
    }

    /// Reads the sessions agent CLIs saved, at most every `PAST_REFRESH`.
    fn refresh_home_past(&mut self, cx: &mut Context<Self>) {
        if self
            .home
            .past_read
            .is_some_and(|at| at.elapsed() < PAST_REFRESH)
        {
            return;
        }
        self.home.past_read = Some(Instant::now());
        let sources: Vec<(String, String)> = self
            .registry
            .agents
            .iter()
            .filter(|a| a.resume.is_some())
            .filter_map(|a| Some((a.id.clone(), a.history.clone()?)))
            .collect();
        cx.spawn(async move |this, cx| {
            let past = cx
                .background_executor()
                .spawn(async move {
                    let mut past: Vec<(String, PastSession)> = sources
                        .iter()
                        .flat_map(|(agent, kind)| {
                            telarterm_agents::history::past_sessions(kind, PAST_PER_AGENT)
                                .into_iter()
                                .map(move |s| (agent.clone(), s))
                        })
                        .collect();
                    past.sort_by_key(|(_, s)| std::cmp::Reverse(s.updated));
                    past
                })
                .await;
            let _ = this.update(cx, |t, cx| {
                t.home.past = past;
                cx.notify();
            });
        })
        .detach();
    }

    /// Home's chats and the agents' own saved sessions (those Home does not
    /// already have), most recent first.
    pub(crate) fn home_history_entries(&self) -> Vec<HistoryEntry<'_>> {
        let saved: std::collections::HashSet<(&str, &str)> = self
            .home
            .conversations
            .iter()
            .filter_map(|c| Some((c.agent_id.as_str(), c.session_id.as_deref()?)))
            .collect();
        // Sessions share few folders: look each folder up once.
        let dirs = self.workspace_dirs();
        let mut places: HashMap<&Path, Option<i64>> = HashMap::new();
        let mut entries: Vec<HistoryEntry<'_>> = self
            .home
            .conversations
            .iter()
            .map(|c| HistoryEntry {
                key: HistoryKey::Saved(c.id),
                title: &c.title,
                agent: &c.agent_id,
                workspace: c.workspace_id,
                cwd: &c.cwd,
                session: c.session_id.as_deref(),
                status: &c.status,
                updated: c.updated_at,
            })
            .collect();
        entries.extend(
            self.home
                .past
                .iter()
                .filter(|(agent, s)| !saved.contains(&(agent.as_str(), s.id.as_str())))
                .map(|(agent, s)| HistoryEntry {
                    key: HistoryKey::Past {
                        agent: agent.clone(),
                        session: s.id.clone(),
                    },
                    title: &s.title,
                    agent,
                    workspace: *places
                        .entry(s.cwd.as_path())
                        .or_insert_with(|| dirs.find(&s.cwd)),
                    cwd: &s.cwd,
                    session: Some(&s.id),
                    status: "saved",
                    updated: s.updated,
                }),
        );
        entries.sort_by_key(|e| std::cmp::Reverse(e.updated));
        entries
    }

    /// The open workspace working in `dir`: one of its terminals is in that
    /// folder (or a parent of it, other than the home folder).
    pub(crate) fn workspace_for_dir(&self, dir: &Path) -> Option<i64> {
        self.workspace_dirs().find(dir)
    }

    /// The folders each open workspace works in, for repeated lookups.
    fn workspace_dirs(&self) -> WorkspaceDirs<'_> {
        WorkspaceDirs {
            home: dirs::home_dir().unwrap_or_default(),
            list: self
                .workspaces
                .iter()
                .map(|ws| {
                    let dirs = ws
                        .terminals
                        .iter()
                        .filter_map(|id| self.terms.get(id).map(|e| e.cwd.as_path()))
                        .chain(self.home.ws_dirs.get(&ws.rec.id).map(PathBuf::as_path))
                        .collect();
                    (ws.rec.id, dirs)
                })
                .collect(),
        }
    }

    /// A terminal of this session already running `session` of `agent`.
    fn terminal_with_session(&self, agent: &str, session: &str) -> Option<i64> {
        self.terms
            .iter()
            .find(|(_, e)| {
                e.tracker.agent_id.as_deref() == Some(agent)
                    && e.rec.recent_agent.as_deref() == Some(agent)
                    && e.rec.recent_session.as_deref() == Some(session)
            })
            .map(|(id, _)| *id)
    }

    /// Opens a history row: its running terminal, else the agent resumed
    /// with `--resume` (or its equivalent) in the session's folder.
    pub(crate) fn home_open_entry(
        &mut self,
        key: &HistoryKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match key {
            HistoryKey::Saved(id) => self.home_open_conversation(*id, window, cx),
            HistoryKey::Past { agent, session } => self.home_open_past(agent, session, window, cx),
        }
    }

    fn home_open_past(
        &mut self,
        agent: &str,
        session: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(terminal) = self.terminal_with_session(agent, session) {
            self.home.open = false;
            self.home.menu = None;
            self.show_terminal(terminal, window, cx);
            cx.notify();
            return;
        }
        let Some(past) = self
            .home
            .past
            .iter()
            .find(|(a, s)| a == agent && s.id == session)
            .map(|(_, s)| s.clone())
        else {
            return;
        };
        if let Some(blocked) = self.home_resume_blocked(agent, Some(session)) {
            let name = self
                .registry
                .get(agent)
                .map(|a| a.name.clone())
                .unwrap_or_else(|| agent.to_owned());
            self.banner = Some((true, blocked.reason(&name)));
            cx.notify();
            return;
        }
        // From now on Home follows it like a chat it started.
        let new = ConversationRecord {
            id: 0,
            title: past.title.clone(),
            agent_id: agent.to_owned(),
            workspace_id: self.workspace_for_dir(&past.cwd),
            cwd: past.cwd.clone(),
            session_id: Some(past.id.clone()),
            status: "ended".into(),
            updated_at: past.updated,
        };
        match self.store.add_conversation(&new) {
            Ok(rec) => {
                let id = rec.id;
                self.home.conversations.push(rec);
                self.home_resume(id, window, cx);
            }
            Err(err) => {
                self.banner = Some((true, format!("Could not save the conversation: {err}")));
                cx.notify();
            }
        }
    }

    /// Folders of open workspaces whose terminals are not loaded yet.
    fn refresh_home_dirs(&mut self) {
        for ws in self.workspaces.iter().filter(|w| !w.loaded) {
            if self.home.ws_dirs.contains_key(&ws.rec.id) {
                continue;
            }
            if let Some(rec) = self
                .store
                .terminals(ws.rec.id)
                .ok()
                .and_then(|t| t.into_iter().next())
            {
                self.home.ws_dirs.insert(ws.rec.id, rec.cwd);
            }
        }
    }

    /// Where a chat in workspace `idx` runs: its focused terminal's folder.
    pub(crate) fn workspace_dir(&self, idx: usize) -> Option<PathBuf> {
        let ws = self.workspaces.get(idx)?;
        ws.active_terminal()
            .or_else(|| ws.terminals.first().copied())
            .and_then(|id| self.terms.get(&id))
            .map(|e| e.cwd.clone())
            .or_else(|| self.home.ws_dirs.get(&ws.rec.id).cloned())
    }

    /// The Chats workspace, created (or reopened) on first use.
    fn chats_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<usize> {
        let saved = self
            .store
            .get(CHATS_KEY)
            .and_then(|v| v.parse::<i64>().ok());
        let find = |t: &Self| {
            t.workspaces
                .iter()
                .position(|w| Some(w.rec.id) == saved)
                .or_else(|| {
                    t.workspaces
                        .iter()
                        .position(|w| w.rec.name == CHATS_WORKSPACE)
                })
        };
        if let Some(idx) = find(self) {
            return Some(idx);
        }
        if let Some(closed) = self
            .closed
            .iter()
            .find(|w| Some(w.id) == saved || w.name == CHATS_WORKSPACE)
            .map(|w| w.id)
        {
            self.reopen_workspace(closed, window, cx);
            return find(self);
        }
        self.new_empty_workspace(CHATS_WORKSPACE).inspect(|idx| {
            let id = self.workspaces[*idx].rec.id;
            if let Err(err) = self.store.set(CHATS_KEY, &id.to_string()) {
                eprintln!("telar: could not remember the Chats workspace: {err}");
            }
        })
    }

    /// A new workspace without terminals; the caller opens the first one.
    pub(crate) fn new_empty_workspace(&mut self, name: &str) -> Option<usize> {
        let name = self.unique_workspace_name(name);
        match self.store.add_workspace(&name) {
            Ok(rec) => {
                self.workspaces.push(WorkspaceState {
                    rec,
                    terminals: vec![],
                    panes: vec![],
                    focused_pane: 0,
                    loaded: true,
                });
                Some(self.workspaces.len() - 1)
            }
            Err(err) => {
                self.banner = Some((true, format!("Could not create workspace: {err}")));
                None
            }
        }
    }

    /// Workspace and folder for a new chat.
    fn home_destination(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(usize, PathBuf)> {
        let home = dirs::home_dir().unwrap_or_default();
        match self.home.target.clone() {
            HomeTarget::Workspace(id) => {
                let Some(idx) = self.workspaces.iter().position(|w| w.rec.id == id) else {
                    self.banner = Some((true, "That workspace is no longer open".into()));
                    return None;
                };
                let dir = self.workspace_dir(idx).unwrap_or(home);
                Some((idx, dir))
            }
            HomeTarget::Folder(path) => {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "Workspace".into());
                let idx = self.new_empty_workspace(&name)?;
                self.home.target = HomeTarget::Workspace(self.workspaces[idx].rec.id);
                Some((idx, path))
            }
            HomeTarget::ChatOnly => Some((self.chats_workspace(window, cx)?, home)),
        }
    }

    /// Opens a terminal in workspace `idx` at `cwd`, runs `command` in it and
    /// shows it (leaving Home).
    fn home_run(
        &mut self,
        idx: usize,
        cwd: PathBuf,
        command: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<i64> {
        // Load the workspace first: loading spawns its saved terminals, and a
        // terminal added before that would be spawned twice.
        if !self.workspaces.get(idx)?.loaded {
            self.activate_workspace(idx, window, cx);
        }
        let id = self.spawn_terminal(idx, cwd, None, window, cx)?;
        let sent = self
            .terms
            .get(&id)
            .is_some_and(|e| e.view.read(cx).write_str(&format!("{command}\r")));
        if !sent {
            self.banner = Some((true, "Could not start the agent in the new terminal".into()));
        }
        self.home.open = false;
        self.home.menu = None;
        self.show_terminal(id, window, cx);
        Some(id)
    }

    /// Starts a chat: the agent CLI with `prompt` in the target's folder.
    pub(crate) fn home_send(&mut self, prompt: &str, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = prompt.trim();
        if prompt.is_empty() {
            return;
        }
        let Some(agent) = self.home_agent().cloned() else {
            self.banner = Some((true, "No agent is ready: install or sign in to one".into()));
            cx.notify();
            return;
        };
        if self.home.agent_status(&agent.id) != Some(Availability::Ready) {
            self.banner = Some((true, format!("{} is not ready yet", agent.name)));
            cx.notify();
            return;
        }
        let session = if agent.assigns_session() {
            match launch::new_session_id() {
                Ok(id) => Some(id),
                Err(err) => {
                    self.banner = Some((true, format!("Could not create a session id: {err}")));
                    cx.notify();
                    return;
                }
            }
        } else {
            None
        };
        let Some(command) = agent.launch_command(prompt, session.as_deref()) else {
            return;
        };
        let Some((idx, cwd)) = self.home_destination(window, cx) else {
            cx.notify();
            return;
        };
        let workspace_id = self.workspaces[idx].rec.id;
        let since = SystemTime::now();
        let Some(terminal) = self.home_run(idx, cwd.clone(), &command, window, cx) else {
            cx.notify();
            return;
        };
        let new = ConversationRecord {
            id: 0,
            title: title_from(prompt),
            agent_id: agent.id.clone(),
            workspace_id: Some(workspace_id),
            cwd: cwd.clone(),
            session_id: session.clone(),
            status: "starting".into(),
            updated_at: unix_now(),
        };
        match self.store.add_conversation(&new) {
            Ok(rec) => {
                let conversation = rec.id;
                self.home.links.insert(
                    conversation,
                    Link {
                        terminal,
                        since: Instant::now(),
                        seen: false,
                    },
                );
                self.home.conversations.insert(0, rec);
                if let Some(session) = &session {
                    self.save_terminal_session(terminal, &agent.id, session);
                } else if let Some(kind) = agent.discover.clone() {
                    let binary = self
                        .home
                        .agents
                        .iter()
                        .flatten()
                        .find(|a| a.id == agent.id)
                        .and_then(|a| a.binary.clone());
                    self.discover_home_session(conversation, kind, binary, cwd, since, cx);
                }
            }
            Err(err) => {
                self.banner = Some((true, format!("Could not save the conversation: {err}")))
            }
        }
        self.home.draft.update(cx, |input, cx| input.clear(cx));
        cx.notify();
    }

    /// Whether `conversation` can be resumed now, and why not.
    pub(crate) fn home_resume_blocked(
        &self,
        agent_id: &str,
        session: Option<&str>,
    ) -> Option<Blocked> {
        let agent = self.registry.get(agent_id);
        if session.is_none() {
            return Some(Blocked::NoSession);
        }
        if agent.is_none_or(|a| a.resume.is_none()) {
            return Some(Blocked::NoResume);
        }
        match self.home.agent_status(agent_id) {
            Some(Availability::Ready) => None,
            Some(Availability::SignIn) => Some(Blocked::SignIn),
            Some(Availability::Install) => Some(Blocked::NotInstalled),
            None if self.home.agents.is_none() => Some(Blocked::Checking),
            None => Some(Blocked::NotInstalled),
        }
    }

    /// Opens a conversation from history: its terminal when it still runs,
    /// else the agent resumed in the same folder.
    pub(crate) fn home_open_conversation(
        &mut self,
        conversation: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let running = self
            .home
            .conversations
            .iter()
            .find(|c| c.id == conversation)
            .and_then(|c| self.terminal_with_session(&c.agent_id, c.session_id.as_deref()?));
        if let Some(terminal) = self
            .home
            .live_terminal(conversation)
            .filter(|t| self.terms.contains_key(t))
            .or(running)
        {
            self.home.open = false;
            self.home.menu = None;
            self.show_terminal(terminal, window, cx);
            cx.notify();
            return;
        }
        self.home_resume(conversation, window, cx);
    }

    /// Relaunches the conversation's agent with its resume flag and session,
    /// in the same folder and workspace.
    pub(crate) fn home_resume(
        &mut self,
        conversation: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(rec) = self
            .home
            .conversations
            .iter()
            .find(|c| c.id == conversation)
            .cloned()
        else {
            return;
        };
        let agent_name = self
            .registry
            .get(&rec.agent_id)
            .map(|a| a.name.clone())
            .unwrap_or_else(|| rec.agent_id.clone());
        if let Some(blocked) = self.home_resume_blocked(&rec.agent_id, rec.session_id.as_deref()) {
            self.banner = Some((true, blocked.reason(&agent_name)));
            cx.notify();
            return;
        }
        let command = rec.session_id.as_deref().and_then(|session| {
            self.registry
                .get(&rec.agent_id)
                .and_then(|a| a.resume_command(session))
        });
        let Some(command) = command else {
            return;
        };
        if !rec.cwd.is_dir() {
            self.banner = Some((
                true,
                format!("The folder {} no longer exists", rec.cwd.display()),
            ));
            cx.notify();
            return;
        }
        let mut idx = rec
            .workspace_id
            .and_then(|id| self.workspaces.iter().position(|w| w.rec.id == id));
        if idx.is_none()
            && let Some(id) = rec
                .workspace_id
                .filter(|id| self.closed.iter().any(|w| w.id == *id))
        {
            self.reopen_workspace(id, window, cx);
            idx = self.workspaces.iter().position(|w| w.rec.id == id);
        }
        // A session started outside Telar goes to the workspace working in
        // its folder, when one is open.
        let idx = idx.or_else(|| {
            let id = self.workspace_for_dir(&rec.cwd)?;
            self.workspaces.iter().position(|w| w.rec.id == id)
        });
        let idx = match idx {
            Some(idx) => idx,
            None => match self.chats_workspace(window, cx) {
                Some(idx) => idx,
                None => {
                    cx.notify();
                    return;
                }
            },
        };
        let workspace_id = self.workspaces[idx].rec.id;
        let Some(terminal) = self.home_run(idx, rec.cwd.clone(), &command, window, cx) else {
            cx.notify();
            return;
        };
        if rec.workspace_id != Some(workspace_id) {
            let _ = self
                .store
                .set_conversation_workspace(conversation, Some(workspace_id));
        }
        if let Some(session) = &rec.session_id {
            self.save_terminal_session(terminal, &rec.agent_id, session);
        }
        self.home.links.insert(
            conversation,
            Link {
                terminal,
                since: Instant::now(),
                seen: false,
            },
        );
        self.set_home_status(conversation, "starting", true);
        if let Some(c) = self
            .home
            .conversations
            .iter_mut()
            .find(|c| c.id == conversation)
        {
            c.workspace_id = Some(workspace_id);
        }
        cx.notify();
    }

    /// A terminal moved to another workspace: its Home chat follows it.
    pub(crate) fn home_terminal_moved(&mut self, terminal: i64, workspace: i64) {
        let moved: Vec<i64> = self
            .home
            .links
            .iter()
            .filter(|(_, l)| l.terminal == terminal)
            .map(|(c, _)| *c)
            .collect();
        for conversation in moved {
            if let Err(err) = self
                .store
                .set_conversation_workspace(conversation, Some(workspace))
            {
                eprintln!("telar: could not update the conversation's workspace: {err}");
                continue;
            }
            if let Some(c) = self
                .home
                .conversations
                .iter_mut()
                .find(|c| c.id == conversation)
            {
                c.workspace_id = Some(workspace);
            }
        }
    }

    pub(crate) fn home_delete(&mut self, conversation: i64, cx: &mut Context<Self>) {
        match self.store.delete_conversation(conversation) {
            Ok(()) => {
                self.home.conversations.retain(|c| c.id != conversation);
                self.home.links.remove(&conversation);
            }
            Err(err) => {
                self.banner = Some((true, format!("Could not delete the conversation: {err}")))
            }
        }
        cx.notify();
    }

    /// The terminal's own resume action (sidebar) uses the same session.
    fn save_terminal_session(&mut self, terminal: i64, agent: &str, session: &str) {
        if self
            .store
            .save_recent_session(terminal, agent, session)
            .is_ok()
            && let Some(entry) = self.terms.get_mut(&terminal)
        {
            entry.rec.recent_agent = Some(agent.to_owned());
            entry.rec.recent_session = Some(session.to_owned());
        }
    }

    fn set_home_status(&mut self, conversation: i64, status: &str, touch: bool) {
        let Some(rec) = self
            .home
            .conversations
            .iter_mut()
            .find(|c| c.id == conversation)
        else {
            return;
        };
        if rec.status == status && !touch {
            return;
        }
        let at = if touch { unix_now() } else { rec.updated_at };
        match self.store.set_conversation_status(conversation, status, at) {
            Ok(()) => {
                rec.status = status.to_owned();
                rec.updated_at = at;
            }
            Err(err) => eprintln!("telar: could not save conversation status: {err}"),
        }
        if touch {
            self.home
                .conversations
                .sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then(b.id.cmp(&a.id)));
        }
    }

    /// Records `session` for `conversation` unless another chat already has it.
    fn set_home_session(&mut self, conversation: i64, session: &str) -> bool {
        if self
            .home
            .conversations
            .iter()
            .any(|c| c.id != conversation && c.session_id.as_deref() == Some(session))
        {
            return false;
        }
        let now = unix_now();
        match self
            .store
            .set_conversation_session(conversation, session, now)
        {
            Ok(true) => {}
            Ok(false) => return false,
            Err(err) => {
                eprintln!("telar: could not save the session id: {err}");
                return false;
            }
        }
        if let Some(rec) = self
            .home
            .conversations
            .iter_mut()
            .find(|c| c.id == conversation)
        {
            rec.session_id = Some(session.to_owned());
            rec.updated_at = now;
        }
        true
    }

    /// A hook reported the session of `terminal`'s agent.
    pub(crate) fn home_session_reported(&mut self, terminal: i64, agent: &str, session: &str) {
        let Some(conversation) = self
            .home
            .links
            .iter()
            .find(|(_, l)| l.terminal == terminal)
            .map(|(c, _)| *c)
        else {
            return;
        };
        let current = self
            .home
            .conversations
            .iter()
            .find(|c| c.id == conversation);
        if current.is_some_and(|c| c.agent_id == agent && c.session_id.as_deref() != Some(session))
        {
            self.set_home_session(conversation, session);
        }
    }

    /// Looks for the session a hookless agent created, until one is found
    /// (by this or by a hook) or `DISCOVER_FOR` passes.
    fn discover_home_session(
        &mut self,
        conversation: i64,
        kind: String,
        binary: Option<PathBuf>,
        cwd: PathBuf,
        since: SystemTime,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            let started = Instant::now();
            while started.elapsed() < DISCOVER_FOR {
                cx.background_executor().timer(DISCOVER_EVERY).await;
                let waiting = this
                    .update(cx, |t, _| {
                        t.home
                            .conversations
                            .iter()
                            .find(|c| c.id == conversation)
                            .is_some_and(|c| c.session_id.is_none())
                    })
                    .unwrap_or(false);
                if !waiting {
                    return;
                }
                let (kind, binary, cwd) = (kind.clone(), binary.clone(), cwd.clone());
                let found = cx
                    .background_executor()
                    .spawn(async move {
                        launch::discover_sessions(&kind, binary.as_deref(), &cwd, since)
                    })
                    .await;
                let done = this
                    .update(cx, |t, cx| {
                        let terminal = t.home.live_terminal(conversation);
                        let agent = t
                            .home
                            .conversations
                            .iter()
                            .find(|c| c.id == conversation)
                            .map(|c| c.agent_id.clone());
                        for session in &found {
                            if t.set_home_session(conversation, session) {
                                if let (Some(terminal), Some(agent)) = (terminal, &agent) {
                                    t.save_terminal_session(terminal, agent, session);
                                }
                                cx.notify();
                                return true;
                            }
                        }
                        false
                    })
                    .unwrap_or(true);
                if done {
                    return;
                }
            }
        })
        .detach();
    }

    /// Follows linked terminals: their agent's state becomes the
    /// conversation's status; a closed terminal or exited agent ends it.
    pub(crate) fn home_sync(&mut self) {
        let mut updates: Vec<(i64, &'static str, bool)> = Vec::new();
        for (conversation, link) in &mut self.home.links {
            let Some(agent) = self
                .home
                .conversations
                .iter()
                .find(|c| c.id == *conversation)
                .map(|c| c.agent_id.as_str())
            else {
                updates.push((*conversation, "ended", true));
                continue;
            };
            let state = self
                .terms
                .get(&link.terminal)
                .map(|e| (e.tracker.agent_id.as_deref() == Some(agent)).then_some(e.tracker.state));
            match state {
                None => updates.push((*conversation, "ended", true)),
                Some(Some(state)) => {
                    link.seen = true;
                    updates.push((*conversation, status_of(state), false));
                }
                Some(None) if !link.seen && link.since.elapsed() < START_GRACE => {}
                Some(None) => updates.push((*conversation, "ended", true)),
            }
        }
        for (conversation, status, unlink) in updates {
            if unlink {
                self.home.links.remove(&conversation);
            }
            self.set_home_status(conversation, status, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_are_one_short_line() {
        assert_eq!(title_from("  fix\n the   bug "), "fix the bug");
        let long = "word ".repeat(40);
        let title = title_from(&long);
        assert_eq!(title.chars().count(), TITLE_MAX);
        assert!(title.ends_with('…'));
    }

    #[test]
    fn buckets_follow_local_days() {
        let day = 86_400;
        // 10:00 local at UTC-5.
        let offset = -5 * 3_600;
        let now = 20 * day + 15 * 3_600;
        assert_eq!(bucket(now - 60, now, offset), Bucket::Today);
        // 23:00 local the day before.
        assert_eq!(bucket(now - 11 * 3_600, now, offset), Bucket::Yesterday);
        assert_eq!(bucket(now - 3 * day, now, offset), Bucket::Week);
        assert_eq!(bucket(now - 30 * day, now, offset), Bucket::Older);
        assert_eq!(bucket(now + 60, now, offset), Bucket::Today);
    }

    #[test]
    fn relative_times_and_greetings() {
        assert_eq!(ago(100, 110), "just now");
        assert_eq!(ago(0, 150), "2m ago");
        assert_eq!(ago(0, 7_200), "2h ago");
        assert_eq!(ago(0, 3 * 86_400), "3d ago");
        assert_eq!(greeting(9 * 3_600, 0), "Good morning");
        assert_eq!(greeting(14 * 3_600, 0), "Good afternoon");
        assert_eq!(greeting(14 * 3_600, 8 * 3_600), "Good evening");
    }

    #[test]
    fn local_dates_name_the_month_and_hide_the_current_year() {
        // 2026-12-14 17:24:00 UTC.
        let ts = 1_797_269_040;
        assert_eq!(local_datetime(ts, ts, 0), "Dec 14, 17:24");
        assert_eq!(local_datetime(ts, ts, -5 * 3_600), "Dec 14, 12:24");
        assert_eq!(local_datetime(0, ts, 0), "Jan 1 1970, 00:00");
        // 2024-02-29 is a leap day.
        assert_eq!(local_datetime(1_709_164_800, ts, 0), "Feb 29 2024, 00:00");
    }

    #[test]
    fn short_session_ids_keep_prefixes() {
        assert_eq!(
            short_session("0b9e3c5a-1111-4222-8333-444455556666"),
            "0b9e3c5a…"
        );
        assert_eq!(short_session("ses_2a3b4c5d6e7f"), "ses_2a3b4c5d…");
        assert_eq!(short_session("abc"), "abc");
    }
}
