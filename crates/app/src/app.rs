//! Root state: workspaces, terminals, agent trackers, ports.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use futures::StreamExt;
use gpui::{
    AppContext as _, Context, Entity, FocusHandle, Focusable, PathPromptOptions, PromptLevel,
    Subscription, Task, Window, actions,
};
use telarterm_agents::{AgentState, AgentTracker, Registry};
use telarterm_hooks::{self as hooks, HookMessage, install};
use telarterm_sys::ProcInfo;
use telarterm_term::{Backend, SpawnOptions, TermStyle, TerminalEvent, TerminalView};
use telarterm_workspace::{Store, TerminalRecord, WorkspaceRecord, Worktree, git};

use crate::input::{InputEvent, TextInput};
use crate::monitor::{self, PortInfo, ScanTarget};
use crate::notify;

actions!(
    telar,
    [
        NewTerminal,
        CloseTerminal,
        SplitRight,
        NextTab,
        PrevTab,
        AddWorkspace,
        OpenFolder,
        NextWorkspace,
        PrevWorkspace,
        OpenCommands,
        ToggleSidebar,
        ToggleInspector,
        Quit,
    ]
);

pub use crate::workspace_state::{MAX_PANES, WorkspaceState};
const SCAN_EVERY: Duration = Duration::from_millis(1200);
/// Worktree lists are re-read this often even if no cwd changed.
const REPO_REFRESH: Duration = Duration::from_secs(10);

pub struct TermEntry {
    pub rec: TerminalRecord,
    pub view: Entity<TerminalView>,
    pub tracker: AgentTracker,
    /// Foreground process (None when the shell is idle).
    pub fg: Option<ProcInfo>,
    pub cwd: PathBuf,
    _sub: Subscription,
}

impl TermEntry {
    pub fn agent_name<'a>(&self, reg: &'a Registry) -> Option<&'a str> {
        self.tracker
            .agent_id
            .as_deref()
            .and_then(|id| reg.get(id))
            .map(|a| a.name.as_str())
    }
}

pub enum ModalKind {
    NewWorkspace,
    NewWorktree { repo: PathBuf },
    RenameTerminal(i64),
    RenameWorkspace(i64),
}

pub struct Modal {
    pub kind: ModalKind,
    pub title: String,
    pub input: Entity<TextInput>,
    _sub: Subscription,
}

pub struct Telar {
    pub store: Store,
    pub registry: Registry,
    pub workspaces: Vec<WorkspaceState>,
    pub active: usize,
    pub terms: HashMap<i64, TermEntry>,
    pub ports: Vec<PortInfo>,
    pub show_other_ports: bool,
    pub modal: Option<Modal>,
    pub banner: Option<(bool, String)>,
    pub hooks_status: HooksStatus,
    pub focus: FocusHandle,
    /// cwd -> main repo (None = not in a repo).
    pub repo_of: HashMap<PathBuf, Option<PathBuf>>,
    /// main repo -> its worktrees (first is the main one).
    pub repos: HashMap<PathBuf, Vec<Worktree>>,
    /// Closed workspaces that can be reopened with their saved state.
    pub closed: Vec<WorkspaceRecord>,
    pub show_closed: bool,
    pub show_sidebar: bool,
    pub show_inspector: bool,
    pub show_commands: bool,
    pub show_workspace_menu: bool,
    pub command_input: Entity<TextInput>,
    command_target: Option<i64>,
    _command_sub: Subscription,
    /// Last layout written to the store, per workspace.
    saved_layouts: HashMap<i64, (Vec<i64>, usize)>,
    /// Set while the app quits, so shells dying don't delete their saved sessions.
    quitting: bool,
    repo_refresh: Option<Task<()>>,
    last_repo_refresh: std::time::Instant,
    _quit: Option<Subscription>,
    pub config: telarterm_config::Config,
    style: std::sync::Arc<TermStyle>,
    sock: PathBuf,
    hook_bin: PathBuf,
    _tasks: Vec<Task<()>>,
    _hook_server: Option<hooks::HookServer>,
}

#[derive(Clone, Copy, Default)]
pub struct HooksStatus {
    pub claude: bool,
    pub codex: bool,
    pub opencode: bool,
}

impl HooksStatus {
    pub fn read() -> Self {
        Self {
            claude: install::claude_installed(&install::claude_settings_path()),
            codex: install::codex_installed(&install::codex_config_path()),
            opencode: install::opencode_installed(&install::opencode_plugin_path()),
        }
    }
    pub fn all(self) -> bool {
        self.claude && self.codex && self.opencode
    }
}

impl Telar {
    pub fn new(
        config: telarterm_config::Config,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let store =
            Store::open(&telarterm_workspace::default_db_path()).expect("could not open database");
        let all = store.workspaces().unwrap_or_default();
        let (closed, mut recs): (Vec<_>, Vec<_>) = all.into_iter().partition(|w| w.closed);
        if recs.is_empty()
            && closed.is_empty()
            && let Ok(r) = store.add_workspace("Main")
        {
            recs.push(r);
        }
        let active_id: Option<i64> = store.get("active_workspace").and_then(|v| v.parse().ok());
        let workspaces: Vec<WorkspaceState> = recs
            .into_iter()
            .map(|rec| WorkspaceState {
                rec,
                terminals: vec![],
                panes: vec![],
                focused_pane: 0,
                loaded: false,
            })
            .collect();
        let active = active_id
            .and_then(|id| workspaces.iter().position(|w| w.rec.id == id))
            .unwrap_or(0);

        let sock = hooks::default_socket_path();
        let hook_bin = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("telar-hook")))
            .unwrap_or_else(|| PathBuf::from("telar-hook"));

        let command_input = cx.new(|cx| TextInput::new("Type a command…", "", cx));
        let command_sub = cx.subscribe_in(
            &command_input,
            window,
            |this, input, ev: &InputEvent, window, cx| match ev {
                InputEvent::Submit(text) if !text.is_empty() => {
                    let target = this.active_ws().and_then(|ws| ws.active_terminal());
                    if this.command_target != target {
                        this.command_input.update(cx, |input, cx| {
                            input.clear(cx);
                        });
                        this.command_target = target;
                        return;
                    }
                    if let Some(e) = target.and_then(|id| this.terms.get(&id)) {
                        e.view.read(cx).write_str(&format!("{text}\r"));
                        input.update(cx, |input, cx| {
                            input.clear(cx);
                        });
                    }
                    this.focus_active_pane(window, cx);
                }
                InputEvent::Cancel => this.focus_active_pane(window, cx),
                _ => {}
            },
        );
        let show_sidebar = store.get("show_sidebar").as_deref() != Some("false");
        let show_inspector = store.get("show_inspector").as_deref() != Some("false");
        let mut this = Self {
            store,
            registry: Registry::load(),
            workspaces,
            active,
            terms: HashMap::new(),
            ports: vec![],
            show_other_ports: false,
            modal: None,
            banner: None,
            hooks_status: HooksStatus::read(),
            focus: cx.focus_handle(),
            closed,
            show_closed: false,
            show_sidebar,
            show_inspector,
            show_commands: false,
            show_workspace_menu: false,
            command_input,
            command_target: None,
            _command_sub: command_sub,
            saved_layouts: HashMap::new(),
            quitting: false,
            repo_of: HashMap::new(),
            repos: HashMap::new(),
            repo_refresh: None,
            last_repo_refresh: std::time::Instant::now(),
            _quit: None,
            style: std::sync::Arc::new(TermStyle::from_config(&config)),
            config,
            sock,
            hook_bin,
            _tasks: vec![],
            _hook_server: None,
        };
        this._quit = Some(cx.on_app_quit(|this, _cx| {
            this.quitting = true;
            this.save_layouts();
            this._hook_server.take();
            async {}
        }));
        this.start_hook_server(window, cx);
        this.start_monitor(window, cx);
        this.activate_workspace(active, window, cx);
        this
    }

    // ---------- background loops ----------

    fn start_hook_server(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match hooks::serve(&self.sock) {
            Ok((server, mut rx)) => {
                self._hook_server = Some(server);
                self._tasks.push(cx.spawn_in(window, async move |this, cx| {
                    while let Some(msg) = rx.next().await {
                        if this
                            .update_in(cx, |t, window, cx| t.on_hook(msg, window, cx))
                            .is_err()
                        {
                            break;
                        }
                    }
                }));
            }
            Err(e) => self.banner = Some((true, format!("Hooks disabled: {e}"))),
        }
    }

    fn start_monitor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let task = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(SCAN_EVERY).await;
                let Ok(targets) = this.update(cx, |t, cx| t.scan_targets(cx)) else {
                    break;
                };
                let result = cx
                    .background_executor()
                    .spawn(async move { monitor::scan(&targets) })
                    .await;
                if this
                    .update_in(cx, |t, window, cx| t.apply_scan(result, window, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        self._tasks.push(task);
    }

    fn scan_targets(&mut self, cx: &mut Context<Self>) -> Vec<ScanTarget> {
        self.terms
            .iter()
            .map(|(id, e)| {
                let b = &e.view.read(cx).backend;
                ScanTarget {
                    term_id: *id,
                    shell_pid: b.shell_pid,
                    fg_pid: b.foreground_pid(),
                }
            })
            .collect()
    }

    fn apply_scan(
        &mut self,
        result: monitor::ScanResult,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focused_term = self.focused_terminal(window, cx);
        let window_active = window.is_window_active();
        let mut transitions = vec![];
        for (id, scan) in result.terms {
            let Some(entry) = self.terms.get_mut(&id) else {
                continue;
            };
            let detected = self
                .registry
                .detect(&scan.fg)
                .map(|(def, p)| (def.id.clone(), p.pid));
            entry
                .tracker
                .on_detect(detected.as_ref().map(|(i, p)| (i.as_str(), *p)));
            entry.fg = scan.fg.into_iter().next();
            if let Some(def) = entry
                .tracker
                .agent_id
                .as_deref()
                .and_then(|i| self.registry.get(i))
            {
                let view = entry.view.read(cx);
                let tail = view.backend.tail_lines(20);
                let since = view.last_output.elapsed();
                let before = entry.tracker.state;
                if entry.tracker.on_screen(def, &tail, since)
                    && entry.tracker.state == AgentState::Waiting
                {
                    transitions.push((id, before, AgentState::Waiting));
                }
            }
            if window_active && focused_term == Some(id) {
                entry.tracker.acknowledge();
            }
            if let Some(cwd) = scan.cwd
                && cwd != entry.cwd
            {
                let _ = self.store.update_terminal_cwd(id, &cwd);
                entry.cwd = cwd;
            }
        }
        self.ports = result.ports;
        self.refresh_repos(false, cx);
        self.save_layouts();
        for (id, _, to) in transitions {
            self.notify_transition(id, to, window, cx);
        }
        cx.notify();
    }

    fn on_hook(&mut self, msg: HookMessage, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.terms.get_mut(&msg.term_id) else {
            return;
        };
        if let Some(def) = entry
            .tracker
            .agent_id
            .as_deref()
            .and_then(|id| self.registry.get(id))
        {
            // Match the declared integration, not the registry ID: custom agent
            // definitions may reuse a built-in hook protocol.
            if def.hook.as_deref() != Some(msg.source.as_str()) {
                return;
            }
        }
        let before = entry.tracker.state;
        entry.tracker.on_hook(&msg.source, &msg.event);
        let after = entry.tracker.state;
        if before != after && after.needs_attention() {
            self.notify_transition(msg.term_id, after, window, cx);
        }
        cx.notify();
    }

    fn pending_notify(&mut self, id: i64, state: AgentState) {
        let Some(entry) = self.terms.get(&id) else {
            return;
        };
        let ws = self.workspaces.iter().find(|w| w.terminals.contains(&id));
        let ws_name = ws.map(|w| w.rec.name.clone()).unwrap_or_default();
        let agent = entry
            .agent_name(&self.registry)
            .unwrap_or("Agent")
            .to_string();
        let what = match state {
            AgentState::Waiting => entry
                .tracker
                .detail
                .clone()
                .unwrap_or_else(|| "needs your input".into()),
            AgentState::Done => "finished".into(),
            AgentState::Error => "failed".into(),
            _ => return,
        };
        notify::send(&format!("Telar · {ws_name}"), &format!("{agent} — {what}"));
    }

    fn notify_transition(
        &mut self,
        id: i64,
        to: AgentState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let visible_and_focused =
            window.is_window_active() && self.focused_terminal(window, cx) == Some(id);
        if !visible_and_focused {
            self.pending_notify(id, to);
        }
    }

    /// Resolve the repo of every terminal cwd (and re-read worktrees) in the background.
    pub fn refresh_repos(&mut self, force: bool, cx: &mut Context<Self>) {
        if self.repo_refresh.is_some() {
            return;
        }
        let cwds: Vec<PathBuf> = self.terms.values().map(|e| e.cwd.clone()).collect();
        let unknown: Vec<PathBuf> = cwds
            .iter()
            .filter(|c| !self.repo_of.contains_key(*c))
            .cloned()
            .collect();
        let periodic = self.last_repo_refresh.elapsed() > REPO_REFRESH;
        if unknown.is_empty() && !periodic && !force {
            return;
        }
        let to_resolve = if periodic || force { cwds } else { unknown };
        let known: Vec<PathBuf> = self.repo_of.values().flatten().cloned().collect();
        self.last_repo_refresh = std::time::Instant::now();
        self.repo_refresh = Some(cx.spawn(async move |this, cx| {
            let (resolved, repos) = cx
                .background_executor()
                .spawn(async move {
                    let resolved: Vec<(PathBuf, Option<PathBuf>)> = to_resolve
                        .into_iter()
                        .map(|c| {
                            let r = git::main_repo(&c);
                            (c, r)
                        })
                        .collect();
                    let mut set: Vec<PathBuf> = known;
                    set.extend(resolved.iter().filter_map(|(_, r)| r.clone()));
                    set.sort();
                    set.dedup();
                    let repos: Vec<(PathBuf, Vec<Worktree>)> = set
                        .into_iter()
                        .map(|r| {
                            let w = git::worktrees(&r);
                            (r, w)
                        })
                        .collect();
                    (resolved, repos)
                })
                .await;
            let _ = this.update(cx, |t, cx| {
                t.repo_of.extend(resolved);
                t.repos = repos.into_iter().collect();
                t.repo_refresh = None;
                cx.notify();
            });
        }));
    }

    /// Repos used by the terminals of `ws`, in order of first appearance.
    pub fn ws_repos(&self, ws: &WorkspaceState) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = vec![];
        for id in &ws.terminals {
            let Some(e) = self.terms.get(id) else {
                continue;
            };
            if let Some(Some(r)) = self.repo_of.get(&e.cwd)
                && !out.contains(r)
            {
                out.push(r.clone());
            }
        }
        out
    }

    // ---------- workspaces ----------

    pub fn active_ws(&self) -> Option<&WorkspaceState> {
        self.workspaces.get(self.active)
    }

    pub fn activate_workspace(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        if idx >= self.workspaces.len() {
            return;
        }
        self.active = idx;
        self.show_workspace_menu = false;
        self.command_input.update(cx, |input, cx| {
            input.clear(cx);
        });
        let _ = self
            .store
            .set("active_workspace", &self.workspaces[idx].rec.id.to_string());
        if !self.workspaces[idx].loaded {
            self.workspaces[idx].loaded = true;
            let recs = self
                .store
                .terminals(self.workspaces[idx].rec.id)
                .unwrap_or_default();
            if recs.is_empty() {
                let start = std::env::current_dir()
                    .ok()
                    .filter(|d| d != Path::new("/"))
                    .unwrap_or_else(|| dirs::home_dir().unwrap_or_default());
                self.spawn_terminal(idx, start, None, window, cx);
            } else {
                for rec in recs {
                    self.spawn_terminal(idx, rec.home.clone(), Some(rec), window, cx);
                }
                // Restore the saved split layout.
                let ws = &mut self.workspaces[idx];
                ws.restore_layout();
            }
        }
        self.focus_active_pane(window, cx);
        cx.notify();
    }

    pub fn new_workspace_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.workspaces.len() + 1;
        self.open_modal(
            ModalKind::NewWorkspace,
            "New workspace",
            "terminal group name",
            &format!("Workspace {n}"),
            window,
            cx,
        );
    }

    pub fn add_workspace(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        match self.store.add_workspace(name) {
            Ok(rec) => {
                self.workspaces.push(WorkspaceState {
                    rec,
                    terminals: vec![],
                    panes: vec![],
                    focused_pane: 0,
                    loaded: false,
                });
                // First terminal of a new workspace starts in ~.
                let idx = self.workspaces.len() - 1;
                self.workspaces[idx].loaded = true;
                let home = dirs::home_dir().unwrap_or_default();
                self.spawn_terminal(idx, home, None, window, cx);
                self.activate_workspace(idx, window, cx);
            }
            Err(e) => self.banner = Some((true, format!("Could not create workspace: {e}"))),
        }
    }

    /// Native folder picker → new terminal there, in the current workspace.
    pub fn open_folder_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open terminal here".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update_in(cx, |t, window, cx| t.new_terminal(Some(path), window, cx));
        })
        .detach();
    }

    fn save_layouts(&mut self) {
        for ws in self.workspaces.iter().filter(|w| w.loaded) {
            let cur = (ws.panes.clone(), ws.focused_pane);
            if self.saved_layouts.get(&ws.rec.id) != Some(&cur) {
                match self.store.save_layout(ws.rec.id, &cur.0, cur.1) {
                    Ok(()) => {
                        self.saved_layouts.insert(ws.rec.id, cur);
                    }
                    Err(err) => eprintln!("telar: could not save workspace layout: {err}"),
                }
            }
        }
    }

    /// Close (keeps everything saved, can be reopened) or delete a workspace.
    pub fn close_workspace(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws) = self.workspaces.get(idx) else {
            return;
        };
        let name = ws.rec.name.clone();
        let workspace_id = ws.rec.id;
        let busy = ws
            .terminals
            .iter()
            .filter(|id| self.terms.get(id).is_some_and(|e| e.fg.is_some()))
            .count();
        let detail = if busy > 0 {
            format!(
                "Closing saves its {} terminals (folders, names, and layout) so you can reopen it later; {busy} running processes will stop.\nDeleting removes it permanently.",
                ws.terminals.len()
            )
        } else {
            format!(
                "Closing saves its {} terminals (folders, names, and layout) so you can reopen it later.\nDeleting removes it permanently.",
                ws.terminals.len()
            )
        };
        let answer = window.prompt(
            PromptLevel::Info,
            &format!("Workspace «{name}»"),
            Some(&detail),
            &["Close", "Delete", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let choice = answer.await.unwrap_or(2);
            if choice == 2 {
                return;
            }
            let _ = this.update_in(cx, |t, window, cx| {
                // Workspace indexes can change while a native prompt is open.
                if let Some(idx) = t.workspaces.iter().position(|w| w.rec.id == workspace_id) {
                    t.do_close_workspace(idx, choice == 1, window, cx);
                }
            });
        })
        .detach();
    }

    pub fn do_close_workspace(
        &mut self,
        idx: usize,
        delete: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if idx >= self.workspaces.len() {
            return;
        }
        self.save_layouts();
        let id = self.workspaces[idx].rec.id;
        let result = if delete {
            self.store.remove_workspace(id)
        } else {
            self.store.set_workspace_closed(id, true)
        };
        if let Err(err) = result {
            self.banner = Some((true, format!("Could not close workspace: {err}")));
            cx.notify();
            return;
        }
        let mut ws = self.workspaces.remove(idx);
        if idx < self.active {
            self.active -= 1;
        }
        self.saved_layouts.remove(&ws.rec.id);
        // Drop the live terminals without deleting their saved records.
        for id in &ws.terminals {
            self.terms.remove(id);
        }
        if delete {
            self.banner = Some((false, format!("Workspace «{}» deleted", ws.rec.name)));
        } else {
            ws.rec.panes = ws.panes.clone();
            ws.rec.focused_pane = ws.focused_pane;
            ws.rec.closed = true;
            self.banner = Some((
                false,
                format!(
                    "Workspace «{}» closed. Reopen it from «Closed».",
                    ws.rec.name
                ),
            ));
            self.closed.push(ws.rec);
        }
        if self.workspaces.is_empty() {
            self.active = 0;
            window.focus(&self.focus);
            cx.notify();
        } else {
            self.activate_workspace(self.active.min(self.workspaces.len() - 1), window, cx);
        }
    }

    pub fn reopen_workspace(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pos) = self.closed.iter().position(|w| w.id == id) else {
            return;
        };
        if let Err(err) = self.store.set_workspace_closed(id, false) {
            self.banner = Some((true, format!("Could not reopen workspace: {err}")));
            cx.notify();
            return;
        }
        let mut rec = self.closed.remove(pos);
        rec.closed = false;
        self.workspaces.push(WorkspaceState {
            rec,
            terminals: vec![],
            panes: vec![],
            focused_pane: 0,
            loaded: false,
        });
        let idx = self.workspaces.len() - 1;
        self.activate_workspace(idx, window, cx);
    }

    pub fn cycle_workspace(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.workspaces.len() as isize;
        if n > 0 {
            let idx = (self.active as isize + delta).rem_euclid(n) as usize;
            self.activate_workspace(idx, window, cx);
        }
    }

    // ---------- terminals ----------

    pub fn spawn_terminal(
        &mut self,
        ws_idx: usize,
        home: PathBuf,
        rec: Option<TerminalRecord>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<i64> {
        let ws = self.workspaces.get(ws_idx)?;
        let is_new = rec.is_none();
        let rec = match rec {
            Some(r) => r,
            None => match self.store.add_terminal(ws.rec.id, &home, None) {
                Ok(r) => r,
                Err(e) => {
                    self.banner = Some((true, format!("Could not create terminal: {e}")));
                    return None;
                }
            },
        };
        let cwd = if rec.cwd.is_dir() {
            rec.cwd.clone()
        } else if home.is_dir() {
            home.clone()
        } else {
            dirs::home_dir().unwrap_or_default()
        };
        let mut env = HashMap::new();
        env.insert(hooks::ENV_TERM_ID.to_string(), rec.id.to_string());
        env.insert(hooks::ENV_SOCK.to_string(), self.sock.display().to_string());
        env.insert("TELAR_WORKSPACE".into(), ws.rec.name.clone());
        let opts = SpawnOptions {
            cwd: cwd.clone(),
            env,
            program: self.config.command.clone(),
            cursor: telarterm_term::cursor_style(&self.config),
        };
        let (backend, rx) = match Backend::spawn(opts) {
            Ok(x) => x,
            Err(e) => {
                if is_new && let Err(err) = self.store.remove_terminal(rec.id) {
                    eprintln!("telar: could not roll back failed terminal: {err}");
                }
                self.banner = Some((true, format!("Could not start shell: {e}")));
                return None;
            }
        };
        let style = self.style.clone();
        let view = cx.new(|cx| TerminalView::from_backend(backend, rx, style, cx));
        let id = rec.id;
        let sub = cx.subscribe_in(
            &view,
            window,
            move |this, _view, ev: &TerminalEvent, window, cx| match ev {
                TerminalEvent::Exited => this.close_terminal(id, window, cx),
                TerminalEvent::TitleChanged | TerminalEvent::Bell => cx.notify(),
                TerminalEvent::Activity => {}
            },
        );
        self.terms.insert(
            id,
            TermEntry {
                rec,
                view,
                tracker: AgentTracker::default(),
                fg: None,
                cwd,
                _sub: sub,
            },
        );
        self.refresh_repos(false, cx);
        let ws = &mut self.workspaces[ws_idx];
        ws.terminals.push(id);
        if ws.panes.is_empty() {
            ws.panes.push(id);
            ws.focused_pane = 0;
        }
        cx.notify();
        Some(id)
    }

    /// New terminal next to the focused one (same worktree), shown in the focused pane.
    pub fn new_terminal(
        &mut self,
        home: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let idx = self.active;
        let Some(ws) = self.workspaces.get(idx) else {
            return;
        };
        let home = home.unwrap_or_else(|| {
            ws.active_terminal()
                .and_then(|id| self.terms.get(&id))
                .map(|e| e.cwd.clone())
                .unwrap_or_else(|| dirs::home_dir().unwrap_or_default())
        });
        if let Some(id) = self.spawn_terminal(idx, home, None, window, cx) {
            self.show_terminal(id, window, cx);
        }
    }

    pub fn split_right(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let idx = self.active;
        let Some(ws) = self.workspaces.get(idx) else {
            return;
        };
        if ws.panes.len() >= MAX_PANES {
            return;
        }
        let home = ws
            .active_terminal()
            .and_then(|id| self.terms.get(&id))
            .map(|e| e.cwd.clone())
            .unwrap_or_else(|| dirs::home_dir().unwrap_or_default());
        if let Some(id) = self.spawn_terminal(idx, home, None, window, cx) {
            let ws = &mut self.workspaces[idx];
            if !ws.panes.contains(&id) {
                ws.panes.push(id);
            }
            ws.focused_pane = ws.panes.iter().position(|p| *p == id).unwrap_or(0);
            self.focus_active_pane(window, cx);
        }
    }

    /// Put `id` in the focused pane of its workspace (switching workspace if needed).
    pub fn show_terminal(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws_idx) = self
            .workspaces
            .iter()
            .position(|w| w.terminals.contains(&id))
        else {
            return;
        };
        if self.active_ws().and_then(|ws| ws.active_terminal()) != Some(id) {
            self.command_input.update(cx, |input, cx| {
                input.clear(cx);
            });
        }
        if ws_idx != self.active {
            self.activate_workspace(ws_idx, window, cx);
        }
        let ws = &mut self.workspaces[ws_idx];
        if let Some(pos) = ws.panes.iter().position(|p| *p == id) {
            ws.focused_pane = pos;
        } else if ws.panes.is_empty() {
            ws.panes.push(id);
            ws.focused_pane = 0;
        } else {
            let fp = ws.focused_pane.min(ws.panes.len() - 1);
            ws.panes[fp] = id;
            ws.focused_pane = fp;
        }
        if let Some(e) = self.terms.get_mut(&id) {
            e.tracker.acknowledge();
        }
        self.focus_active_pane(window, cx);
        cx.notify();
    }

    pub fn close_terminal(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        if self.quitting {
            return;
        }
        self.terms.remove(&id);
        let _ = self.store.remove_terminal(id);
        for ws in &mut self.workspaces {
            ws.remove_terminal(id);
        }
        self.focus_active_pane(window, cx);
        cx.notify();
    }

    pub fn close_pane(&mut self, pane: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws) = self.workspaces.get_mut(self.active) else {
            return;
        };
        if ws.hide_pane(pane) {
            self.focus_active_pane(window, cx);
        }
    }

    pub fn cycle_tab(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws) = self.workspaces.get(self.active) else {
            return;
        };
        let n = ws.terminals.len() as isize;
        if n == 0 {
            return;
        }
        let cur = ws
            .active_terminal()
            .and_then(|a| ws.terminals.iter().position(|t| *t == a))
            .unwrap_or(0) as isize;
        let id = ws.terminals[(cur + delta).rem_euclid(n) as usize];
        self.show_terminal(id, window, cx);
    }

    pub fn focus_active_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal.is_some() || self.show_commands || self.show_workspace_menu {
            return;
        }
        let Some(id) = self.active_ws().and_then(|w| w.active_terminal()) else {
            window.focus(&self.focus);
            return;
        };
        if let Some(e) = self.terms.get(&id) {
            window.focus(&e.view.focus_handle(cx));
        }
    }

    /// Terminal whose view currently has keyboard focus.
    pub fn focused_terminal(&self, window: &Window, cx: &gpui::App) -> Option<i64> {
        let ws = self.active_ws()?;
        ws.panes.iter().copied().find(|id| {
            self.terms
                .get(id)
                .is_some_and(|e| e.view.focus_handle(cx).is_focused(window))
        })
    }

    /// Keep `focused_pane` in sync when the user clicks into a pane.
    pub fn sync_focused_pane(&mut self, window: &Window, cx: &mut Context<Self>) {
        if let Some(id) = self.focused_terminal(window, cx) {
            let ws = &mut self.workspaces[self.active];
            if let Some(p) = ws.panes.iter().position(|x| *x == id) {
                ws.focused_pane = p;
            }
        }
        // Covers every route to a different target: pane clicks, splits, closes,
        // workspace changes and tabs. Never carry a draft into another process.
        let target = self.active_ws().and_then(|ws| ws.active_terminal());
        if self.command_target != target {
            self.command_target = target;
            self.command_input.update(cx, |input, cx| {
                input.clear(cx);
            });
        }
    }

    pub fn display_name(&self, id: i64, cx: &gpui::App) -> String {
        let Some(e) = self.terms.get(&id) else {
            return "?".into();
        };
        if let Some(n) = &e.rec.name {
            return n.clone();
        }
        if let Some(a) = e.agent_name(&self.registry) {
            return a.to_string();
        }
        if let Some(fg) = &e.fg {
            return fg
                .args
                .first()
                .map(|a| a.rsplit('/').next().unwrap_or(a).to_string())
                .unwrap_or_else(|| fg.name.clone());
        }
        let title = &e.view.read(cx).title;
        if !title.is_empty() {
            return title.clone();
        }
        e.cwd
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "shell".into())
    }

    /// Ports owned by terminal `id`.
    pub fn ports_of(&self, id: i64) -> Vec<&PortInfo> {
        self.ports.iter().filter(|p| p.owner == Some(id)).collect()
    }

    // ---------- worktrees ----------

    pub fn open_modal(
        &mut self,
        kind: ModalKind,
        title: &str,
        placeholder: &str,
        initial: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_workspace_menu = false;
        self.show_commands = false;
        let input = cx.new(|cx| TextInput::new(placeholder.to_string(), initial, cx));
        let sub = cx.subscribe_in(
            &input,
            window,
            |this, _input, ev: &InputEvent, window, cx| match ev {
                InputEvent::Submit(text) => this.submit_modal(text.clone(), window, cx),
                InputEvent::Cancel => this.dismiss_modal(window, cx),
            },
        );
        window.focus(&input.focus_handle(cx));
        self.modal = Some(Modal {
            kind,
            title: title.into(),
            input,
            _sub: sub,
        });
        cx.notify();
    }

    pub fn dismiss_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.modal = None;
        self.focus_active_pane(window, cx);
        cx.notify();
    }

    fn submit_modal(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(modal) = self.modal.take() else {
            return;
        };
        match modal.kind {
            ModalKind::NewWorkspace => {
                let name = if text.is_empty() {
                    format!("Workspace {}", self.workspaces.len() + 1)
                } else {
                    text
                };
                self.add_workspace(&name, window, cx);
                return;
            }
            ModalKind::NewWorktree { ref repo } => {
                if text.is_empty() {
                    self.modal = Some(modal);
                    return;
                }
                let repo = repo.clone();
                let workspace_id = self.active_ws().map(|ws| ws.rec.id);
                cx.spawn_in(window, async move |this, cx| {
                    let result = cx
                        .background_executor()
                        .spawn(async move { git::add_worktree(&repo, &text) })
                        .await;
                    let _ = this.update_in(cx, |t, window, cx| {
                        match result {
                            Ok(path) => {
                                t.refresh_repos(true, cx);
                                t.banner = Some((
                                    false,
                                    format!("Worktree created at {}", path.display()),
                                ));
                                // Completion belongs to the originating workspace,
                                // never to one selected while Git was running.
                                if let Some(idx) = t
                                    .workspaces
                                    .iter()
                                    .position(|w| Some(w.rec.id) == workspace_id)
                                    && let Some(id) = t.spawn_terminal(idx, path, None, window, cx)
                                    && t.active == idx
                                {
                                    t.show_terminal(id, window, cx);
                                }
                            }
                            Err(e) => {
                                t.banner = Some((true, format!("git worktree add failed: {e}")))
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            ModalKind::RenameTerminal(id) => {
                let name = (!text.is_empty()).then_some(text);
                let _ = self.store.rename_terminal(id, name.as_deref());
                if let Some(e) = self.terms.get_mut(&id) {
                    e.rec.name = name;
                }
            }
            ModalKind::RenameWorkspace(id) => {
                if !text.is_empty() {
                    let _ = self.store.rename_workspace(id, &text);
                    if let Some(w) = self.workspaces.iter_mut().find(|w| w.rec.id == id) {
                        w.rec.name = text;
                    }
                }
            }
        }
        self.focus_active_pane(window, cx);
        cx.notify();
    }

    pub fn remove_worktree(
        &mut self,
        repo: PathBuf,
        wt: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("Delete worktree {}?", wt.display()),
            Some("Runs `git worktree remove`. Fails if there are uncommitted changes."),
            &["Delete", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let worktree = wt.clone();
            let result = cx
                .background_executor()
                .spawn(async move { git::remove_worktree(&repo, &worktree, false) })
                .await;
            let _ = this.update_in(cx, |t, window, cx| {
                match result {
                    Ok(()) => {
                        let ids: Vec<i64> = t
                            .terms
                            .iter()
                            .filter(|(_, e)| e.cwd.starts_with(&wt))
                            .map(|(id, _)| *id)
                            .collect();
                        for id in ids {
                            t.close_terminal(id, window, cx);
                        }
                        t.refresh_repos(true, cx);
                        t.banner = Some((false, "Worktree deleted".into()));
                    }
                    Err(e) => t.banner = Some((true, format!("Could not delete: {e}"))),
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ---------- ports ----------

    pub fn kill_port(&mut self, port: PortInfo, window: &mut Window, cx: &mut Context<Self>) {
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("Stop :{} ({})?", port.port, port.cmd),
            Some(&format!("Sends SIGTERM to PID {}.", port.pid)),
            &["Stop", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            telarterm_sys::kill_term(port.pid);
            let _ = this.update(cx, |t, cx| {
                t.ports
                    .retain(|p| !(p.port == port.port && p.pid == port.pid));
                cx.notify();
            });
        })
        .detach();
    }

    // ---------- hooks ----------

    pub fn install_hooks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let hook = self.hook_bin.clone();
        let answer = window.prompt(
            PromptLevel::Info,
            "Install Telar hooks?",
            Some(&format!(
                "This will add {} to:\n• ~/.claude/settings.json (preserving your existing hooks)\n• ~/.codex/config.toml (notify)\n• ~/.config/opencode/plugins/telar.js\n\nA .telar-backup copy will be saved. Hooks do nothing outside Telar.",
                hook.display()
            )),
            &["Install", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let mut msgs = vec![];
            let mut err = false;
            for (name, r) in [
                (
                    "Claude",
                    install::install_claude(&install::claude_settings_path(), &hook),
                ),
                (
                    "Codex",
                    install::install_codex(&install::codex_config_path(), &hook),
                ),
                (
                    "opencode",
                    install::install_opencode(&install::opencode_plugin_path()),
                ),
            ] {
                match r {
                    Ok(install::Outcome::Installed) => msgs.push(format!("{name} ✓")),
                    Ok(install::Outcome::AlreadyInstalled) => {
                        msgs.push(format!("{name} (already installed)"))
                    }
                    Err(e) => {
                        err = true;
                        msgs.push(format!("{name}: {e}"))
                    }
                }
            }
            let _ = this.update(cx, |t, cx| {
                t.hooks_status = HooksStatus::read();
                t.banner = Some((
                    err,
                    format!("Hooks: {}. Restart running agents.", msgs.join(" · ")),
                ));
                cx.notify();
            });
        })
        .detach();
    }

    pub fn open_in_browser(&self, port: u16) {
        let _ = std::process::Command::new("open")
            .arg(format!("http://localhost:{port}"))
            .spawn();
    }
}
