//! Agent dashboard: every agent of every open workspace, grouped by workspace
//! and working copy. It is drawn over the terminal area and never touches the
//! panes, so closing it returns to exactly the same layout and focus.
use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::{FocusHandle, ScrollHandle, Task};

use super::*;

/// How often the open dashboard redraws so "time in state" keeps ticking.
const TICK: Duration = Duration::from_secs(1);
/// Card width: two or three columns in a typical window.
const CARD_W: f32 = 290.;

/// Which agents the dashboard lists. Chosen by the user, never inferred.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum StateFilter {
    #[default]
    All,
    Working,
    /// Waiting for input (a question or a permission).
    Waiting,
    /// Finished its turn and not yet seen.
    Done,
    /// Stopped with an error.
    Failed,
}

impl StateFilter {
    const ALL: [Self; 5] = [
        Self::All,
        Self::Working,
        Self::Waiting,
        Self::Done,
        Self::Failed,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Working => "Working",
            Self::Waiting => "Waiting",
            Self::Done => "Done",
            Self::Failed => "Failed",
        }
    }

    pub(crate) fn matches(self, state: AgentState) -> bool {
        match self {
            Self::All => true,
            Self::Working => state == AgentState::Running,
            Self::Waiting => state == AgentState::Waiting,
            Self::Done => state == AgentState::Done,
            Self::Failed => state == AgentState::Error,
        }
    }
}

pub(crate) struct Dashboard {
    focus: FocusHandle,
    filter: StateFilter,
    /// Card highlighted with the arrow keys (terminal id); Enter opens it.
    selected: Option<i64>,
    scroll: ScrollHandle,
    _tick: Task<()>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum PlaceKind {
    /// The repository's main checkout.
    Primary,
    Worktree,
    /// A folder outside any Git repository.
    Folder,
}

/// The working copy an agent runs in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Place {
    pub repo: Option<PathBuf>,
    pub path: PathBuf,
    /// Branch (or detached head) for Git checkouts, the folder otherwise.
    pub label: String,
    pub kind: PlaceKind,
}

impl Place {
    /// Repositories first (main checkout before its worktrees), plain folders last.
    fn order_key(&self) -> (bool, Option<&Path>, PlaceKind, &str, &Path) {
        (
            self.kind == PlaceKind::Folder,
            self.repo.as_deref(),
            self.kind,
            self.label.as_str(),
            self.path.as_path(),
        )
    }
}

/// One agent to place on the dashboard. `workspace` is the workspace's position
/// in the top bar; `value` is what the card needs (a terminal id in the app).
pub(crate) struct Item<T> {
    pub workspace: usize,
    pub place: Place,
    pub state: AgentState,
    pub value: T,
}

pub(crate) struct PlaceGroup<T> {
    pub place: Place,
    pub agents: Vec<T>,
}

pub(crate) struct WorkspaceGroup<T> {
    pub workspace: usize,
    pub places: Vec<PlaceGroup<T>>,
}

/// Groups agents by workspace (top-bar order), then working copy. Agents keep
/// the order they arrive in (the sidebar order), so cards don't jump around
/// when a state changes. Workspaces left without a matching agent are dropped.
pub(crate) fn group_agents<T>(
    items: impl IntoIterator<Item = Item<T>>,
    filter: StateFilter,
) -> Vec<WorkspaceGroup<T>> {
    let mut groups: Vec<WorkspaceGroup<T>> = Vec::new();
    for item in items {
        if !filter.matches(item.state) {
            continue;
        }
        let ws = match groups.iter().position(|g| g.workspace == item.workspace) {
            Some(i) => &mut groups[i],
            None => {
                groups.push(WorkspaceGroup {
                    workspace: item.workspace,
                    places: Vec::new(),
                });
                groups.last_mut().expect("just pushed")
            }
        };
        match ws
            .places
            .iter_mut()
            .find(|p| p.place.path == item.place.path)
        {
            Some(place) => place.agents.push(item.value),
            None => ws.places.push(PlaceGroup {
                place: item.place,
                agents: vec![item.value],
            }),
        }
    }
    groups.sort_by_key(|g| g.workspace);
    for group in &mut groups {
        group
            .places
            .sort_by(|a, b| a.place.order_key().cmp(&b.place.order_key()));
    }
    groups
}

/// Cards in reading order, for keyboard navigation.
pub(crate) fn flatten<T: Copy>(groups: &[WorkspaceGroup<T>]) -> Vec<T> {
    groups
        .iter()
        .flat_map(|g| &g.places)
        .flat_map(|p| p.agents.iter().copied())
        .collect()
}

/// Moves the keyboard selection by `delta`, clamped to the list. With nothing
/// selected yet, any move starts on the first card.
pub(crate) fn step(order: &[i64], current: Option<i64>, delta: isize) -> Option<i64> {
    let last = order.len().checked_sub(1)?;
    let Some(at) = current.and_then(|id| order.iter().position(|x| *x == id)) else {
        return order.first().copied();
    };
    let next = at.saturating_add_signed(delta).min(last);
    Some(order[next])
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Counts {
    pub working: usize,
    pub waiting: usize,
    pub done: usize,
    pub error: usize,
    pub idle: usize,
}

impl Counts {
    pub(crate) fn of(states: impl IntoIterator<Item = AgentState>) -> Self {
        let mut counts = Self::default();
        for state in states {
            match state {
                AgentState::Running => counts.working += 1,
                AgentState::Waiting => counts.waiting += 1,
                AgentState::Done => counts.done += 1,
                AgentState::Error => counts.error += 1,
                AgentState::Idle => counts.idle += 1,
            }
        }
        counts
    }

    pub(crate) fn total(self) -> usize {
        self.working + self.waiting + self.done + self.error + self.idle
    }

    /// Non-zero states in a fixed order, for the summary line.
    fn parts(self) -> Vec<(AgentState, usize)> {
        [
            (AgentState::Running, self.working),
            (AgentState::Waiting, self.waiting),
            (AgentState::Done, self.done),
            (AgentState::Error, self.error),
            (AgentState::Idle, self.idle),
        ]
        .into_iter()
        .filter(|(_, n)| *n > 0)
        .collect()
    }
}

/// What the card says the agent is doing: hook detail, then tool activity,
/// then a plain sentence for the state.
fn card_detail(tracker: &telarterm_agents::AgentTracker) -> String {
    if let Some(detail) = tracker
        .detail
        .as_deref()
        .filter(|d| !d.is_empty() && !d.eq_ignore_ascii_case(tracker.state.label()))
    {
        return detail.to_owned();
    }
    if let Some(activity) = tracker.activity {
        return activity.to_owned();
    }
    match tracker.state {
        AgentState::Running => "Working",
        AgentState::Waiting => "Waiting for input",
        AgentState::Done => "Finished its turn",
        AgentState::Error => "Stopped with an error",
        AgentState::Idle => "Ready for a new prompt",
    }
    .to_owned()
}

fn home_relative(path: &Path) -> String {
    let home = dirs::home_dir().unwrap_or_default();
    path.strip_prefix(&home)
        .map(|p| format!("~/{}", p.display()))
        .unwrap_or_else(|_| path.display().to_string())
}

fn chip(text: impl Into<SharedString>) -> Div {
    div()
        .flex_shrink_0()
        .px_1()
        .rounded(px(4.))
        .border_1()
        .border_color(theme::glass(0.12))
        .text_size(px(10.))
        .text_color(c(ui::muted()))
        .child(text.into())
}

fn state_pill(state: AgentState, seconds: u64) -> Div {
    let tone = c(state_color(state));
    div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap(px(5.))
        .px(px(7.))
        .py(px(2.))
        .rounded_full()
        .bg(tone.opacity(0.14))
        .text_size(px(11.))
        .text_color(c(ui::text2()))
        .child(dot(tone, 6.))
        .child(format!("{} · {}", state.label(), elapsed(seconds)))
}

impl Telar {
    pub(crate) fn dashboard_open(&self) -> bool {
        self.dashboard.is_some()
    }

    /// Focus target while the dashboard is open (used by `focus_active_pane`).
    pub(crate) fn dashboard_focus(&self) -> Option<FocusHandle> {
        self.dashboard.as_ref().map(|d| d.focus.clone())
    }

    pub(crate) fn toggle_dashboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dashboard.is_some() {
            self.close_dashboard(window, cx);
            return;
        }
        if self.modal.is_some() || self.show_hook_picker || self.settings_panel.is_some() {
            return;
        }
        if self.show_commands {
            self.close_commands(window, cx);
        }
        self.workspace_menu = None;
        self.show_workspace_menu = false;
        self.show_color_menu = false;
        self.tree_menu = None;
        self.hovered_row = None;
        let tick = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });
        let focus = cx.focus_handle();
        window.focus(&focus);
        self.dashboard = Some(Dashboard {
            focus,
            filter: StateFilter::default(),
            selected: None,
            scroll: ScrollHandle::new(),
            _tick: tick,
        });
        cx.notify();
    }

    pub(crate) fn close_dashboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dashboard.take().is_some() {
            self.focus_active_pane(window, cx);
            cx.notify();
        }
    }

    /// Opens the agent's workspace and terminal, leaving the dashboard.
    fn open_dashboard_agent(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        self.dashboard = None;
        self.show_terminal(id, window, cx);
    }

    fn set_dashboard_filter(&mut self, filter: StateFilter, cx: &mut Context<Self>) {
        if let Some(d) = self.dashboard.as_mut() {
            d.filter = filter;
            cx.notify();
        }
    }

    /// The working copy of an agent's terminal, as the sidebar tree groups it.
    fn agent_place(&self, entry: &TermEntry) -> Place {
        let checkout = self
            .repo_of
            .get(&entry.cwd)
            .and_then(|r| r.as_ref())
            .and_then(|repo| {
                self.repos
                    .get(repo)?
                    .iter()
                    .filter(|w| entry.cwd.starts_with(&w.path))
                    .max_by_key(|w| w.path.as_os_str().len())
                    .map(|w| (repo, w))
            });
        match checkout {
            Some((repo, w)) => Place {
                repo: Some(repo.clone()),
                path: w.path.clone(),
                label: w.label(),
                kind: if w.is_main {
                    PlaceKind::Primary
                } else {
                    PlaceKind::Worktree
                },
            },
            None => Place {
                repo: None,
                path: entry.cwd.clone(),
                label: home_relative(&entry.cwd),
                kind: PlaceKind::Folder,
            },
        }
    }

    /// Every agent of every open workspace, in top-bar then sidebar order.
    /// Closed workspaces are not in `workspaces`; ones not opened this session
    /// have no terminals yet, so they contribute nothing.
    fn dashboard_items(&self) -> Vec<Item<i64>> {
        self.workspaces
            .iter()
            .enumerate()
            .flat_map(|(wi, ws)| {
                self.ordered_agents(ws)
                    .into_iter()
                    .map(move |(id, entry)| Item {
                        workspace: wi,
                        place: self.agent_place(entry),
                        state: entry.tracker.state,
                        value: id,
                    })
            })
            .collect()
    }

    fn dashboard_key(
        &mut self,
        ev: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(d) = self.dashboard.as_ref() else {
            return;
        };
        let key = ev.keystroke.key.as_str();
        let modified = ev.keystroke.modifiers.modified();
        let delta = match key {
            "up" | "left" if !modified => -1,
            "down" | "right" if !modified => 1,
            "escape" => {
                cx.stop_propagation();
                self.close_dashboard(window, cx);
                return;
            }
            "enter" if !modified => {
                let order = flatten(&group_agents(self.dashboard_items(), d.filter));
                let target = d
                    .selected
                    .filter(|id| order.contains(id))
                    .or(order.first().copied());
                cx.stop_propagation();
                if let Some(id) = target {
                    self.open_dashboard_agent(id, window, cx);
                }
                return;
            }
            _ => return,
        };
        let order = flatten(&group_agents(self.dashboard_items(), d.filter));
        let selected = step(&order, d.selected, delta);
        if let Some(d) = self.dashboard.as_mut() {
            d.selected = selected;
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn render_dashboard(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = self.dashboard.as_ref()?;
        let items = self.dashboard_items();
        let counts = Counts::of(items.iter().map(|i| i.state));
        let with_agents: Vec<usize> = items.iter().map(|i| i.workspace).collect();
        let groups = group_agents(items, d.filter);
        let order = flatten(&groups);
        let selected = d.selected.filter(|id| order.contains(id));
        let current = self.active_ws().and_then(|ws| ws.active_terminal());

        let body: AnyElement = if self.workspaces.is_empty() {
            self.dashboard_empty(
                "No open workspaces",
                "Create or reopen a workspace from the top bar to see its agents here.",
                None,
                cx,
            )
        } else if counts.total() == 0 {
            self.dashboard_empty(
                "No agents running",
                "Start an agent such as Claude Code, Codex or OpenCode in any terminal and it appears here.",
                None,
                cx,
            )
        } else if groups.is_empty() {
            self.dashboard_empty(
                "No agents match this filter",
                &format!(
                    "None of the {} agents is in \u{201c}{}\u{201d}.",
                    counts.total(),
                    d.filter.label()
                ),
                Some(("Show all agents", StateFilter::All)),
                cx,
            )
        } else {
            div()
                .flex()
                .flex_col()
                .gap(px(22.))
                .children(
                    groups
                        .iter()
                        .map(|group| self.dashboard_workspace(group, selected, current, cx)),
                )
                .into_any_element()
        };

        let idle_workspaces: Vec<(usize, &WorkspaceState)> = self
            .workspaces
            .iter()
            .enumerate()
            .filter(|(i, _)| !with_agents.contains(i))
            .collect();

        Some(
            div()
                .id("agent-dashboard")
                .key_context("AgentDashboard")
                .track_focus(&d.focus)
                .absolute()
                // Between the top bar and the status bar, over sidebar, panes and panel.
                .top(px(46.))
                .bottom(px(28.))
                .left(px(theme::GAP))
                .right(px(theme::GAP))
                .rounded(px(theme::PIECE_RADIUS))
                .overflow_hidden()
                .occlude()
                .flex()
                .flex_col()
                .bg(c(ui::glass()))
                .on_key_down(cx.listener(Self::dashboard_key))
                // ⌘W leaves the dashboard, like Settings.
                .on_action(cx.listener(|this, _: &CloseTerminal, window, cx| {
                    this.close_dashboard(window, cx)
                }))
                // Actions on the hidden terminal: show it first, then run them.
                .on_action(cx.listener(|this, _: &SplitRight, window, cx| {
                    this.close_dashboard(window, cx);
                    cx.propagate();
                }))
                .on_action(cx.listener(|this, _: &ToggleRawInput, window, cx| {
                    this.close_dashboard(window, cx);
                    cx.propagate();
                }))
                .child(self.dashboard_header(d, counts, cx))
                .child(
                    div()
                        .id("agent-dashboard-scroll")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&d.scroll)
                        .px(px(24.))
                        .pt(px(4.))
                        .pb(px(24.))
                        .flex()
                        .flex_col()
                        .gap(px(22.))
                        .child(body)
                        .when(counts.total() > 0 && !idle_workspaces.is_empty(), |el| {
                            el.child(self.dashboard_idle_workspaces(&idle_workspaces, cx))
                        }),
                )
                .into_any_element(),
        )
    }

    fn dashboard_header(&self, d: &Dashboard, counts: Counts, cx: &mut Context<Self>) -> Div {
        let summary: Vec<Div> = counts
            .parts()
            .into_iter()
            .map(|(state, n)| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .child(dot(c(state_color(state)), 6.))
                    .child(format!("{n} {}", state.label()))
            })
            .collect();
        div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(10.))
            .px(px(24.))
            .pt(px(18.))
            .pb(px(14.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(icon(icons::LAYOUT_DASHBOARD, 18., c(ui::text())))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(px(17.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Agent dashboard"),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(c(ui::muted()))
                                    .child("Agents across all open workspaces"),
                            ),
                    )
                    .child(
                        button("close-dashboard", "Close")
                            .flex_shrink_0()
                            .child(kbd("Esc"))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.close_dashboard(window, cx)
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .children(StateFilter::ALL.map(|filter| {
                                let on = d.filter == filter;
                                div()
                                    .id(SharedString::from(format!(
                                        "dashboard-filter-{}",
                                        filter.label()
                                    )))
                                    .px(px(10.))
                                    .h(px(26.))
                                    .flex()
                                    .items_center()
                                    .rounded(px(7.))
                                    .border_1()
                                    .border_color(if on {
                                        c(ui::blue()).opacity(0.5)
                                    } else {
                                        theme::glass(0.10)
                                    })
                                    .bg(if on {
                                        c(ui::blue()).opacity(0.14)
                                    } else {
                                        theme::glass(0.04)
                                    })
                                    .text_size(px(12.))
                                    .text_color(c(if on { ui::text() } else { ui::text2() }))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::glass(0.08)))
                                    .child(filter.label())
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.set_dashboard_filter(filter, cx)
                                    }))
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .text_size(px(12.))
                            .text_color(c(ui::muted()))
                            .children(summary),
                    ),
            )
    }

    fn dashboard_empty(
        &self,
        title: &str,
        body: &str,
        action: Option<(&str, StateFilter)>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .pt(px(80.))
            .flex()
            .flex_col()
            .items_center()
            .gap_2()
            .text_color(c(ui::muted()))
            .child(icon(icons::BOT, 28., c(ui::muted())))
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c(ui::text2()))
                    .child(title.to_owned()),
            )
            .child(div().text_size(px(12.5)).child(body.to_owned()))
            .when_some(action, |d, (label, filter)| {
                d.child(
                    button("dashboard-empty-action", label)
                        .mt_2()
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.set_dashboard_filter(filter, cx)
                        })),
                )
            })
            .into_any_element()
    }

    fn dashboard_workspace(
        &self,
        group: &WorkspaceGroup<i64>,
        selected: Option<i64>,
        current: Option<i64>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ws = &self.workspaces[group.workspace];
        let n: usize = group.places.iter().map(|p| p.agents.len()).sum();
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .pb(px(6.))
                    .border_b_1()
                    .border_color(ui::divider())
                    .child(self.workspace_marker(&ws.rec, 12.))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(ws.rec.name.clone()),
                    )
                    .when(group.workspace == self.active, |d| d.child(chip("current")))
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(c(ui::muted()))
                            .child(if n == 1 {
                                "1 agent".to_owned()
                            } else {
                                format!("{n} agents")
                            }),
                    ),
            )
            .children(group.places.iter().map(|place| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(self.dashboard_place_header(&place.place))
                    .child(
                        div().flex().flex_wrap().gap(px(10.)).children(
                            place
                                .agents
                                .iter()
                                .map(|id| self.dashboard_card(*id, selected, current, cx)),
                        ),
                    )
            }))
            .into_any_element()
    }

    fn dashboard_place_header(&self, place: &Place) -> Div {
        let (kind_icon, kind) = match place.kind {
            PlaceKind::Primary => (icons::GIT_BRANCH, Some("primary")),
            PlaceKind::Worktree => (icons::GIT_FORK, Some("worktree")),
            PlaceKind::Folder => (icons::FOLDER, None),
        };
        let repo = place
            .repo
            .as_ref()
            .and_then(|r| r.file_name())
            .map(|n| n.to_string_lossy().into_owned());
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .min_w_0()
            .text_size(px(12.))
            .child(icon(kind_icon, 13., c(ui::muted())))
            .when_some(repo, |d, repo| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(c(ui::text2()))
                        .child(repo),
                )
            })
            .child(
                div()
                    .flex_shrink_0()
                    .font_family(theme::mono())
                    .text_color(c(ui::text2()))
                    .child(place.label.clone()),
            )
            .children(kind.map(chip))
            .when(place.kind != PlaceKind::Folder, |d| {
                d.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(theme::mono())
                        .text_size(px(11.))
                        .text_color(c(ui::muted()))
                        .child(home_relative(&place.path)),
                )
            })
    }

    fn dashboard_card(
        &self,
        id: i64,
        selected: Option<i64>,
        current: Option<i64>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(entry) = self.terms.get(&id) else {
            return div().into_any_element();
        };
        let tracker = &entry.tracker;
        let name = entry
            .agent_name(&self.registry)
            .map(str::to_owned)
            .unwrap_or_else(|| self.display_name(id, cx));
        let tab = self
            .workspaces
            .iter()
            .find_map(|ws| ws.terminals.iter().position(|t| *t == id))
            .map(|i| i + 1);
        let terminal = match (&entry.rec.name, tab) {
            (Some(named), _) => named.clone(),
            (None, Some(n)) => format!("Terminal {n}"),
            (None, None) => "Terminal".to_owned(),
        };
        let state = tracker.state;
        let tone = c(state_color(state));
        let is_selected = selected == Some(id);
        let border = if is_selected {
            c(ui::blue()).opacity(0.7)
        } else if matches!(state, AgentState::Waiting | AgentState::Error) {
            tone.opacity(0.45)
        } else {
            theme::glass(0.10)
        };
        div()
            .id(("dashboard-agent", id as u64))
            .w(px(CARD_W))
            .flex()
            .flex_col()
            .gap(px(7.))
            .p(px(11.))
            .rounded(px(10.))
            .border_1()
            .border_color(border)
            .bg(if is_selected {
                c(ui::blue()).opacity(0.08)
            } else {
                theme::glass(0.04)
            })
            .cursor_pointer()
            .hover(|s| s.bg(theme::glass(0.08)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(dot(c(self.agent_color(entry)), 7.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(name),
                    )
                    .child(state_pill(state, tracker.since.elapsed().as_secs())),
            )
            .child(
                div()
                    .h(px(34.))
                    .text_size(px(12.))
                    .line_clamp(2)
                    .text_color(c(ui::text2()))
                    .child(card_detail(tracker)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(11.))
                    .text_color(c(ui::muted()))
                    .child(icon(icons::SQUARE_TERMINAL, 12., c(ui::muted())))
                    .child(div().flex_1().min_w_0().truncate().child(terminal))
                    .when(current == Some(id), |d| d.child(chip("current"))),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.open_dashboard_agent(id, window, cx)
            }))
            .into_any_element()
    }

    /// Open workspaces without agents, so none silently disappears.
    fn dashboard_idle_workspaces(
        &self,
        workspaces: &[(usize, &WorkspaceState)],
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(section("Workspaces without agents").px_0())
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .children(workspaces.iter().map(|(i, ws)| {
                        let i = *i;
                        button(("dashboard-idle-ws", ws.rec.id as u64), "")
                            .h(px(28.))
                            .text_size(px(12.))
                            .child(self.workspace_marker(&ws.rec, 10.))
                            .child(ws.rec.name.clone())
                            .when(!ws.loaded, |d| d.child(chip("not opened yet")))
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.dashboard = None;
                                this.activate_workspace(i, window, cx);
                            }))
                    })),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(repo: Option<&str>, path: &str, label: &str, kind: PlaceKind) -> Place {
        Place {
            repo: repo.map(PathBuf::from),
            path: PathBuf::from(path),
            label: label.into(),
            kind,
        }
    }

    fn main_checkout() -> Place {
        place(Some("/r/app"), "/r/app", "main", PlaceKind::Primary)
    }

    fn feature_tree() -> Place {
        place(Some("/r/app"), "/r/app-feat", "feat", PlaceKind::Worktree)
    }

    fn folder() -> Place {
        place(None, "/tmp/scratch", "/tmp/scratch", PlaceKind::Folder)
    }

    fn item(workspace: usize, place: Place, state: AgentState, value: i64) -> Item<i64> {
        Item {
            workspace,
            place,
            state,
            value,
        }
    }

    #[test]
    fn groups_by_workspace_then_working_copy() {
        let groups = group_agents(
            [
                item(1, folder(), AgentState::Running, 10),
                item(0, feature_tree(), AgentState::Waiting, 1),
                item(0, main_checkout(), AgentState::Done, 2),
                item(0, feature_tree(), AgentState::Idle, 3),
                item(1, main_checkout(), AgentState::Error, 11),
            ],
            StateFilter::All,
        );
        assert_eq!(
            groups.iter().map(|g| g.workspace).collect::<Vec<_>>(),
            [0, 1]
        );
        let first: Vec<_> = groups[0]
            .places
            .iter()
            .map(|p| (p.place.kind, p.agents.clone()))
            .collect();
        // Main checkout before its worktrees; agents keep their sidebar order.
        assert_eq!(
            first,
            [
                (PlaceKind::Primary, vec![2]),
                (PlaceKind::Worktree, vec![1, 3]),
            ]
        );
        // Plain folders come after repositories.
        let second: Vec<_> = groups[1].places.iter().map(|p| p.place.kind).collect();
        assert_eq!(second, [PlaceKind::Primary, PlaceKind::Folder]);
        assert_eq!(flatten(&groups), [2, 1, 3, 11, 10]);
    }

    #[test]
    fn filter_drops_states_and_empty_workspaces() {
        let items = || {
            [
                item(0, main_checkout(), AgentState::Running, 1),
                item(0, main_checkout(), AgentState::Waiting, 2),
                item(1, folder(), AgentState::Idle, 3),
                item(2, folder(), AgentState::Error, 4),
                item(2, folder(), AgentState::Done, 5),
            ]
        };
        let working = group_agents(items(), StateFilter::Working);
        assert_eq!(flatten(&working), [1]);
        assert_eq!(working.len(), 1);
        assert_eq!(flatten(&group_agents(items(), StateFilter::Waiting)), [2]);
        assert_eq!(flatten(&group_agents(items(), StateFilter::Done)), [5]);
        let failed = group_agents(items(), StateFilter::Failed);
        assert_eq!(flatten(&failed), [4]);
        assert_eq!(failed.iter().map(|g| g.workspace).collect::<Vec<_>>(), [2]);
        assert!(group_agents(Vec::<Item<i64>>::new(), StateFilter::All).is_empty());
    }

    #[test]
    fn regrouping_follows_state_changes() {
        let items = vec![
            item(0, main_checkout(), AgentState::Running, 1),
            item(0, main_checkout(), AgentState::Running, 2),
        ];
        assert!(group_agents(items, StateFilter::Waiting).is_empty());
        let items = vec![
            item(0, main_checkout(), AgentState::Waiting, 1),
            item(0, main_checkout(), AgentState::Running, 2),
        ];
        assert_eq!(flatten(&group_agents(items, StateFilter::Waiting)), [1]);
    }

    #[test]
    fn keyboard_steps_stay_in_bounds() {
        let order = [5, 7, 9];
        assert_eq!(step(&order, None, 1), Some(5));
        assert_eq!(step(&order, None, -1), Some(5));
        assert_eq!(step(&order, Some(5), 1), Some(7));
        assert_eq!(step(&order, Some(9), 1), Some(9));
        assert_eq!(step(&order, Some(5), -1), Some(5));
        // A selection that vanished (filtered out, terminal closed) restarts.
        assert_eq!(step(&order, Some(42), 1), Some(5));
        assert_eq!(step(&[], Some(5), 1), None);
    }

    #[test]
    fn counts_cover_every_state() {
        let counts = Counts::of([
            AgentState::Running,
            AgentState::Running,
            AgentState::Waiting,
            AgentState::Done,
            AgentState::Error,
            AgentState::Idle,
        ]);
        assert_eq!(
            counts,
            Counts {
                working: 2,
                waiting: 1,
                done: 1,
                error: 1,
                idle: 1,
            }
        );
        assert_eq!(counts.total(), 6);
        assert_eq!(
            Counts::of([AgentState::Done]).parts(),
            [(AgentState::Done, 1)]
        );
    }

    #[test]
    fn card_detail_prefers_hook_detail_then_activity() {
        let mut tracker = telarterm_agents::AgentTracker::default();
        tracker.state = AgentState::Waiting;
        assert_eq!(card_detail(&tracker), "Waiting for input");
        tracker.activity = Some("Editing files");
        assert_eq!(card_detail(&tracker), "Editing files");
        tracker.detail = Some("permission: Bash".into());
        assert_eq!(card_detail(&tracker), "permission: Bash");
        // A detail that only repeats the state adds nothing.
        tracker.detail = Some("awaiting input".into());
        assert_eq!(card_detail(&tracker), "Editing files");
    }
}
