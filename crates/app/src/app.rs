//! Root state: workspaces, terminals, agent trackers, ports.
pub(crate) mod agent_usage;
mod appearance;
pub(crate) mod attachments;
pub(crate) mod background;
pub mod completion;
pub(crate) mod editor;
pub(crate) mod files;
pub(crate) mod home;
pub(crate) mod inbox;
mod operations;
pub(crate) mod port_actions;
mod project_runtimes;
mod repositories;
mod terminals;
mod workspaces;
pub(crate) mod worktrees;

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
use telarterm_term::shell_integration::Integration;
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
        OpenSettings,
        ToggleSidebar,
        ToggleInspector,
        ToggleDashboard,
        OpenInZed,
        ToggleRawInput,
        ToggleEditor,
        ToggleFullEditor,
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
    pub observed_session_tokens: Option<(String, u64)>,
    /// Foreground process (None when the shell is idle).
    pub fg: Option<ProcInfo>,
    pub agent_cwd: Option<PathBuf>,
    pub running_command: Option<String>,
    pub cwd: PathBuf,
    /// A program (TUI, agent, server…) owns the terminal: it gets the keyboard and the
    /// composer hides. Otherwise the shell is idle and only the composer takes typing.
    pub interactive: bool,
    /// User chose raw PTY input at the shell prompt (native completion, vi-mode…).
    pub raw_input: bool,
    /// Latest shell context for completions (integration state or fallback).
    pub shell: Option<std::sync::Arc<telarterm_complete::ShellContext>>,
    state_mtime: Option<std::time::SystemTime>,
    project_runtimes: project_runtimes::ProjectRuntimes,
    _sub: Subscription,
    hook_token: String,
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
    /// `launch`: agent command started in the new worktree's terminal.
    NewWorktree {
        repo: PathBuf,
        launch: Option<String>,
    },
    RenameTerminal(i64),
    RenameWorkspace(i64),
    CloseTerminal(i64),
    CloseWorkspace(i64),
    DeleteClosedWorkspace(i64),
    /// A listening server and what can be done with it: open, copy, go to its
    /// terminal, restart or stop (those two ask first, in the same dialog).
    OpenPort(Box<port_actions::PortMenu>),
    InstallAgentHook {
        agent: install::Agent,
        usage: bool,
    },
    UninstallAgentHook(install::Agent),
    DuplicateWorkspaceName {
        id: i64,
        name: String,
    },
    /// Quit Telar while terminals still run programs.
    QuitApp,
    /// Two or more agents share one working copy; `mover` is the later one.
    AgentClash {
        repo: PathBuf,
        mover: i64,
        names: Vec<String>,
    },
}

pub struct Modal {
    pub kind: ModalKind,
    pub title: String,
    pub input: Entity<TextInput>,
    _sub: Subscription,
}

pub struct Telar {
    pub store: Store,
    git: git::Client,
    notifications: Option<notify::Service>,
    pub registry: Registry,
    pub workspaces: Vec<WorkspaceState>,
    pub active: usize,
    pub terms: HashMap<i64, TermEntry>,
    agent_usage_worker: Option<agent_usage::AgentUsageWorker>,
    agent_usage_totals: HashMap<&'static str, telarterm_workspace::usage::TokenTotals>,
    /// Account rate limits per hook source, shared by every terminal and
    /// restored from the usage ledger at launch.
    agent_quotas: HashMap<String, agent_usage::AccountQuotas>,
    /// Last Codex log read per terminal, to skip unchanged files.
    codex_rollouts: HashMap<i64, (PathBuf, std::time::SystemTime)>,
    codex_poll: std::time::Instant,
    codex_polling: bool,
    pub ports: Vec<PortInfo>,
    /// Stable agent attribution for listeners whose PID is not a terminal descendant.
    pub(crate) port_agent_owners: HashMap<(u16, u32), (i64, String)>,
    pub show_other_ports: bool,
    /// Terminals with a port stop or restart in progress.
    pub(crate) port_busy: std::collections::HashSet<i64>,
    pub modal: Option<Modal>,
    pub banner: Option<(bool, String)>,
    pub toasts: Vec<background::Toast>,
    /// Files or a pasted image waiting for ↵ (insert paths) or Esc.
    pub attachments: Option<attachments::Attachments>,
    /// Worktrees the user closed (by path): hidden until reopened, never deleted.
    pub closed_worktrees: std::collections::HashSet<PathBuf>,
    pub tree_menu: Option<worktrees::TreeMenu>,
    /// Terminals whose sidebar row just appeared or moved: (when, animation id).
    pub tree_flash: HashMap<i64, (std::time::Instant, u64)>,
    /// Working copy each terminal was in at the last check (None until the first).
    tree_seen: Option<HashMap<i64, PathBuf>>,
    tree_flash_seq: u64,
    pub attachment_focus: gpui::FocusHandle,
    next_toast: u64,
    /// Notification deduplication and per-workspace overrides.
    pub(crate) attention: crate::attention::Attention,
    pub hooks_status: HooksStatus,
    pub show_hook_picker: bool,
    pub installing_hook: bool,
    pub pending_hook_nudge: Option<(i64, install::Agent)>,
    pub dismissed_hook_nudges: std::collections::HashSet<(i64, install::Agent)>,
    /// A newer nightly build the user has not skipped yet.
    pub update_available: Option<crate::update::Manifest>,
    /// Build opened with Download this session: not offered again until relaunch.
    pub update_opened: Option<String>,
    pub focus: FocusHandle,
    /// cwd -> main repo (None = not in a repo).
    pub repo_of: HashMap<PathBuf, Option<PathBuf>>,
    /// main repo -> its worktrees (first is the main one).
    pub repos: HashMap<PathBuf, Vec<Worktree>>,
    /// Closed workspaces that can be reopened with their saved state.
    pub closed: Vec<WorkspaceRecord>,
    pub show_closed: bool,
    /// Highlighted saved workspace while searching from the new-workspace modal.
    pub saved_workspace_selection: Option<usize>,
    pub show_sidebar: bool,
    pub show_inspector: bool,
    /// How wide the user made the side panels and the viewer.
    pub(crate) panel_sizes: crate::ui::resize::PanelSizes,
    /// Keep-screen-awake toggle and its options (saved across launches).
    pub(crate) awake: crate::keep_awake::Awake,
    /// Agent needs-you inbox and whether the right panel shows it.
    pub inbox: inbox::InboxState,
    pub(crate) panel_tab: files::PanelTab,
    /// The Files panel: changed paths and the working copy's tree.
    pub(crate) files: files::FilesState,
    pub(crate) editor: editor::EditorUi,
    pub show_commands: bool,
    pub show_workspace_menu: bool,
    /// Top bar: one tab per workspace (false) or a single grouped selector (true).
    pub tabs_grouped: bool,
    pub show_color_menu: bool,
    /// Sidebar row under the mouse, which shows its detail popover.
    pub hovered_row: Option<String>,
    /// Workspace id -> chosen color (absent = default from `WS_COLORS`).
    pub(crate) workspace_menu: Option<crate::ui::workspace_menu::WorkspaceMenu>,
    pub(crate) workspace_menu_focus: FocusHandle,
    pub(crate) reorder: crate::ui::reorder::ReorderState,
    pub(crate) ws_icons: HashMap<i64, String>,
    pub ws_colors: HashMap<i64, u32>,
    /// Filter field of the command palette.
    pub palette_input: Entity<TextInput>,
    /// Highlighted palette row (↑/↓; Enter runs it).
    pub palette_selected: usize,
    pub palette_scroll: gpui::ScrollHandle,
    _palette_subs: Vec<Subscription>,
    pub command_input: Entity<TextInput>,
    command_target: Option<i64>,
    _command_sub: Subscription,
    /// Last layout written to the store, per workspace.
    saved_layouts: HashMap<i64, (Vec<i64>, usize)>,
    /// Set while the app quits, so shells dying don't delete their saved sessions.
    quitting: bool,
    /// Agent terminals already asked about sharing a working copy.
    /// The user accepted quitting with running processes.
    quit_confirmed: bool,
    pub(crate) clash_prompted: std::collections::HashSet<i64>,
    repo_refresh: Option<Task<()>>,
    last_repo_refresh: std::time::Instant,
    _quit: Option<Subscription>,
    pub config: telarterm_config::Config,
    pub window_material: crate::window_material::WindowMaterial,
    pub(crate) appearance_baseline: telarterm_config::Config,
    pub appearance: crate::settings::Preferences,
    pub theme_catalog: Vec<crate::settings::Theme>,
    pub appearance_error: Option<String>,
    pub local_warp_themes: Option<Vec<crate::settings::Theme>>,
    pub local_warp_scan_pending: bool,
    pub settings_panel: Option<crate::ui::settings::SettingsPanel>,
    /// Cross-workspace agent dashboard, drawn over the terminal area when open.
    pub(crate) dashboard: Option<crate::ui::dashboard::Dashboard>,
    /// The Home tab: chats with agent CLIs and their history.
    pub(crate) home: home::Home,
    pub(crate) onboarding: Option<crate::ui::onboarding::Onboarding>,
    /// The tour was considered for this launch (shown at most once).
    pub(crate) onboarding_checked: bool,
    pub(crate) style: std::sync::Arc<TermStyle>,
    sock: PathBuf,
    pub(crate) hook_bin: PathBuf,
    _tasks: Vec<Task<()>>,
    _hook_server: Option<hooks::HookServer>,
    pub completion: completion::Completion,
    /// Shell integration scripts and per-session state files (None = disabled/failed).
    integration: Option<Integration>,
}

#[derive(Clone, Copy)]
pub struct HooksStatus {
    pub agents: [install::Status; 3],
    pub claude_usage: Option<install::Status>,
}

impl HooksStatus {
    pub fn action_label(&self) -> Option<&'static str> {
        if self.agents.contains(&install::Status::UpdateAvailable) {
            Some("Update Hooks")
        } else if self.agents.contains(&install::Status::NotInstalled) {
            Some("Install Hooks")
        } else {
            None
        }
    }

    pub fn read(hook_bin: &Path) -> Self {
        // Our own plugin is upgraded in place so new events (subagents…) arrive
        // without asking the user to reinstall hooks.
        if let Err(err) = install::refresh_opencode(&install::opencode_plugin_path()) {
            eprintln!("telar: could not update the OpenCode plugin: {err}");
        }
        let mut agents = install::Agent::ALL.map(|agent| agent.status(hook_bin));
        if agents[1] == install::Status::NotInstalled
            && install::codex_installed(&install::codex_config_path())
        {
            agents[1] = install::Status::UpdateAvailable;
        }
        let settings = install::claude_settings_path();
        let mut claude_usage = install::claude_usage_status(&settings, hook_bin);
        // With Claude hooks on, context and limits are always collected: the
        // status line is enabled, or the user's own one is wrapped (it still
        // draws the bar). settings.json is backed up first.
        if agents[0] == install::Status::Installed
            && std::env::var_os("TELAR_TEST_HIDDEN").is_none()
            && matches!(
                claude_usage,
                Some(install::Status::NotInstalled | install::Status::UpdateAvailable)
            )
        {
            match install::install_claude_usage(&settings, hook_bin) {
                Ok(_) => claude_usage = Some(install::Status::Installed),
                Err(err) => eprintln!("telar: could not enable Claude usage metrics: {err}"),
            }
        }
        Self {
            agents,
            claude_usage,
        }
    }
}

impl Telar {
    pub fn new(
        config: telarterm_config::Config,
        startup: crate::startup::Startup,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let crate::startup::Startup {
            store,
            records: all,
            server,
            events,
            socket: sock,
            usage_path,
        } = startup;
        let appearance_baseline = config;
        let theme_catalog = crate::settings::builtins();
        let (appearance, load_error) = crate::settings::Preferences::load(&store);
        let effective = appearance.resolve(&appearance_baseline, &theme_catalog);
        let mut window_material = crate::window_material::WindowMaterial::default();
        window_material.update(
            window,
            appearance.blur,
            appearance.blur_radius,
            effective.config.background_opacity,
        );
        crate::theme::set(&effective.config, effective.is_default, effective.accent);
        let appearance_error = load_error.or(effective.error);
        let config = effective.config;
        if std::env::var_os("TELAR_PRINT_CONFIG").is_some() {
            println!("{config:#?}");
        }
        let ws_colors: HashMap<i64, u32> = all
            .iter()
            .filter_map(|w| {
                let hex = store.get(&format!("ws_color:{}", w.id))?;
                Some((
                    w.id,
                    u32::from_str_radix(hex.trim_start_matches('#'), 16).ok()?,
                ))
            })
            .collect();
        let ws_icons = all
            .iter()
            .filter_map(|w| {
                store
                    .get(&format!("ws_icon:{}", w.id))
                    .map(|icon| (w.id, icon))
            })
            .collect();
        let mut reorder = crate::ui::reorder::ReorderState::default();
        match store.worktree_order() {
            Ok(rows) => reorder.restore_worktrees(rows),
            Err(error) => eprintln!("telar: could not load worktree order: {error}"),
        }
        let attention = crate::attention::Attention::load(&store, all.iter().map(|w| w.id));
        let (closed, recs): (Vec<_>, Vec<_>) = all.into_iter().partition(|w| w.closed);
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

        let hook_bin = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("telar-hook")))
            .unwrap_or_else(|| PathBuf::from("telar-hook"));

        let command_input = cx.new(|cx| {
            let mut input = TextInput::new("Type a command…", "", cx);
            input.set_rich_paste(true);
            input
        });
        let palette_input =
            cx.new(|cx| TextInput::new("Search resources · workspace:query · > commands", "", cx));
        let palette_subs = vec![
            cx.observe(&palette_input, |_, _, cx| cx.notify()),
            cx.subscribe_in(
                &palette_input,
                window,
                |this, _, ev: &InputEvent, window, cx| match ev {
                    InputEvent::Submit(_) => this.run_first_command(window, cx),
                    InputEvent::Cancel => this.close_commands(window, cx),
                    InputEvent::Changed => this.palette_selected = 0,
                    InputEvent::PasteRequest => {}
                },
            ),
        ];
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
                    let mut text = text.clone();
                    if this.completion.mode == completion::ComposerMode::Ai
                        && let Some(id) = target
                    {
                        match this.ai_command(id, &text) {
                            Some(command) => text = command,
                            None => {
                                this.banner = Some((
                                    true,
                                    "No AI agent found on PATH (claude, codex, opencode…)".into(),
                                ));
                                cx.notify();
                                return;
                            }
                        }
                        this.set_composer_mode(completion::ComposerMode::Command, cx);
                    }
                    if let Some((id, e)) = target.and_then(|id| Some((id, this.terms.get(&id)?))) {
                        if e.view.read(cx).write_str(&format!("{text}\r")) {
                            this.record_submitted(id, &text);
                            input.update(cx, |input, cx| input.clear(cx));
                        } else {
                            this.banner = Some((
                                true,
                                "Terminal input is disconnected; draft was kept".into(),
                            ));
                            cx.notify();
                        }
                    }
                    this.focus_active_pane(window, cx);
                }
                InputEvent::Cancel => this.focus_active_pane(window, cx),
                InputEvent::Changed => this.composer_changed(cx),
                InputEvent::PasteRequest => {
                    this.paste_into(attachments::PasteTarget::Composer, window, cx)
                }
                _ => {}
            },
        );
        let home = home::Home::new(&store, window, cx);
        let show_sidebar = store.get("show_sidebar").as_deref() != Some("false");
        let show_inspector = store.get("show_inspector").as_deref() != Some("false");
        let awake = crate::keep_awake::Awake::new(
            (store.get("keep_awake").as_deref() == Some("true"))
                .then(|| {
                    crate::keep_awake::KeepAwake::start()
                        .map_err(|err| eprintln!("telar: could not keep the screen awake: {err}"))
                        .ok()
                })
                .flatten(),
            store.get("keep_awake_auto_off").as_deref() == Some("true"),
            store.get("waiting_sound").as_deref() == Some("true"),
        );
        let tabs_grouped = store.get("tab_mode").as_deref() != Some("all");
        let notifications = notify::Service::new()
            .map_err(|err| eprintln!("telar: notifications unavailable: {err}"))
            .ok();
        let registry = Registry::load();
        let completion = completion::Completion::new(&store, &registry);
        let closed_worktrees = worktrees::load_closed(&store);
        let integration = (store.get("shell_integration").as_deref() != Some("false"))
            .then(|| {
                Integration::install(&telarterm_workspace::default_data_dir())
                    .map_err(|err| eprintln!("telar: shell integration unavailable: {err}"))
                    .ok()
            })
            .flatten();
        // Single instance and no shells yet: every state file is a leftover.
        if let Some(integration) = &integration {
            integration.prune(&[]);
        }
        let show_closed = !closed.is_empty();
        let inbox = inbox::InboxState::load(&store);
        let panel_tab = files::PanelTab::load(&store);
        let panel_sizes = crate::ui::resize::PanelSizes::load(&store);
        let mut this = Self {
            store,
            git: git::Client::default(),
            notifications,
            registry,
            workspaces,
            active,
            terms: HashMap::new(),
            agent_usage_worker: None,
            agent_usage_totals: HashMap::new(),
            agent_quotas: HashMap::new(),
            codex_rollouts: HashMap::new(),
            codex_poll: std::time::Instant::now(),
            codex_polling: false,
            toasts: Vec::new(),
            attachments: None,
            closed_worktrees,
            tree_menu: None,
            tree_flash: HashMap::new(),
            tree_seen: None,
            tree_flash_seq: 0,
            attachment_focus: cx.focus_handle(),
            next_toast: 0,
            attention,
            ports: vec![],
            port_agent_owners: HashMap::new(),
            show_other_ports: false,
            port_busy: Default::default(),
            modal: None,
            banner: None,
            hooks_status: HooksStatus::read(&hook_bin),
            show_hook_picker: false,
            pending_hook_nudge: None,
            update_available: None,
            update_opened: None,
            dismissed_hook_nudges: std::collections::HashSet::new(),
            installing_hook: false,
            focus: cx.focus_handle(),
            closed,
            show_closed,
            saved_workspace_selection: None,
            show_sidebar,
            show_inspector,
            panel_sizes,
            panel_tab,
            awake,
            inbox,
            files: files::FilesState::default(),
            editor: editor::EditorUi::default(),
            show_commands: false,
            show_workspace_menu: false,
            tabs_grouped,
            show_color_menu: false,
            hovered_row: None,
            ws_colors,
            ws_icons,
            reorder,
            workspace_menu: None,
            workspace_menu_focus: cx.focus_handle(),
            palette_input,
            _palette_subs: palette_subs,
            command_input,
            command_target: None,
            _command_sub: command_sub,
            saved_layouts: HashMap::new(),
            quitting: false,
            quit_confirmed: false,
            clash_prompted: Default::default(),
            repo_of: HashMap::new(),
            repos: HashMap::new(),
            repo_refresh: None,
            last_repo_refresh: std::time::Instant::now(),
            _quit: None,
            // Terminals sit directly on the window glass, like the rest of the chrome.
            style: std::sync::Arc::new(TermStyle {
                background_opacity: 0.0,
                block_style: appearance.block_style,
                highlight_commands: appearance.highlight_commands,
                ..TermStyle::from_config(&config)
            }),
            config,
            window_material,
            appearance_baseline,
            appearance,
            theme_catalog,
            appearance_error,
            local_warp_themes: None,
            local_warp_scan_pending: false,
            settings_panel: None,
            dashboard: None,
            home,
            onboarding: None,
            onboarding_checked: false,
            sock,
            hook_bin,
            _tasks: vec![],
            _hook_server: None,
            completion,
            integration,
            palette_selected: 0,
            palette_scroll: gpui::ScrollHandle::new(),
        };
        this._quit = Some(cx.on_app_quit(|this, cx| {
            this.quitting = true;
            this.terminate_processes(cx);
            this.git.cancel();
            for term in this.terms.values_mut() {
                term.project_runtimes.cancel();
            }
            this.notifications.take();
            this.save_layouts();
            this._hook_server.take();
            async {}
        }));
        let weak = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            weak.update(cx, |this, cx| this.request_quit(window, cx))
                .unwrap_or(true)
        });
        this.start_agent_usage(usage_path, cx);
        this.prune_pasted_images(cx);
        this.start_hook_server(server, events, window, cx);
        this.start_monitor(window, cx);
        this.start_update_check(window, cx);
        this.activate_workspace(active, window, cx);
        this
    }
}

impl Drop for Telar {
    fn drop(&mut self) {
        self.git.cancel();
        self.notifications.take();
        self._hook_server.take();
    }
}

#[cfg(test)]
mod hook_status_tests {
    use super::HooksStatus;
    use telarterm_hooks::install::Status;

    #[test]
    fn hooks_action_is_hidden_when_all_agents_are_installed() {
        let status = HooksStatus {
            agents: [Status::Installed; 3],
            claude_usage: None,
        };
        assert_eq!(status.action_label(), None);
    }

    #[test]
    fn updates_take_precedence_over_install_actions() {
        let status = HooksStatus {
            agents: [
                Status::Installed,
                Status::UpdateAvailable,
                Status::NotInstalled,
            ],
            claude_usage: None,
        };
        assert_eq!(status.action_label(), Some("Update Hooks"));
    }

    #[test]
    fn missing_hooks_show_install_action() {
        let status = HooksStatus {
            agents: [Status::Installed, Status::NotInstalled, Status::Installed],
            claude_usage: None,
        };
        assert_eq!(status.action_label(), Some("Install Hooks"));
    }
}
