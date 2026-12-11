//! When an agent transition notifies, which repeats are dropped, and where a
//! click on the notification leads. Pure: no GPUI, no subprocesses.
use std::collections::HashMap;
use std::time::{Duration, Instant};

use telarterm_agents::AgentState;
use telarterm_workspace::Store;

use crate::settings::NotifyPrefs;

/// URL scheme declared in the packaged app's Info.plist (scripts/package-macos.sh).
pub const SCHEME: &str = "telar";
/// Hook and screen detection can both report one change, and the screen fallback
/// can flicker out of a state and back; repeats inside this window are dropped
/// even after the agent briefly left the state.
pub const FLAP_WINDOW: Duration = Duration::from_secs(10);

/// Per-workspace notification override. A workspace can only be quieter than
/// the global settings, never louder.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WorkspaceNotify {
    /// Follow Settings › Notify when an agent.
    #[default]
    Inherit,
    /// Waiting for input and errors only; finished turns stay silent.
    AttentionOnly,
    Off,
}

impl WorkspaceNotify {
    pub const ALL: [Self; 3] = [Self::Inherit, Self::AttentionOnly, Self::Off];

    pub fn store_key(workspace: i64) -> String {
        format!("ws_notify:{workspace}")
    }

    /// Stored value; `Inherit` is stored as the absence of a value.
    pub fn as_str(self) -> Option<&'static str> {
        match self {
            Self::Inherit => None,
            Self::AttentionOnly => Some("attention"),
            Self::Off => Some("off"),
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "attention" => Some(Self::AttentionOnly),
            "off" => Some(Self::Off),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Inherit => "Notifications: As in Settings",
            Self::AttentionOnly => "Notifications: Input and Errors Only",
            Self::Off => "Notifications: Off",
        }
    }
}

/// Whether a transition into `to` raises any notification (toast or native).
pub fn wants(prefs: NotifyPrefs, workspace: WorkspaceNotify, to: AgentState) -> bool {
    if prefs.quiet {
        return false;
    }
    let enabled = match to {
        AgentState::Done => prefs.done,
        AgentState::Waiting => prefs.waiting,
        AgentState::Error => prefs.error,
        AgentState::Idle | AgentState::Running => false,
    };
    enabled
        && match workspace {
            WorkspaceNotify::Inherit => true,
            WorkspaceNotify::AttentionOnly => to != AgentState::Done,
            WorkspaceNotify::Off => false,
        }
}

/// Identity of the agent run a notification is about: the hook session when one
/// is known, otherwise the agent process.
pub fn session_key(agent: Option<&str>, session: Option<&str>, pid: Option<u32>) -> String {
    let agent = agent.unwrap_or("agent");
    match (session, pid) {
        (Some(session), _) => format!("{agent}:session:{session}"),
        (None, Some(pid)) => format!("{agent}:pid:{pid}"),
        (None, None) => agent.to_owned(),
    }
}

struct Notified {
    session: String,
    state: AgentState,
    at: Instant,
    /// The terminal was seen in another state since; the next entry is a new transition.
    left: bool,
}

/// One notification per terminal, agent session and state transition.
#[derive(Default)]
pub struct Dedup {
    last: HashMap<i64, Notified>,
}

impl Dedup {
    /// Records and admits a transition unless it repeats the last notified one:
    /// same terminal, session and state, with the agent still in that state (or
    /// back in it within [`FLAP_WINDOW`]).
    pub fn admit(&mut self, terminal: i64, session: &str, to: AgentState, now: Instant) -> bool {
        if let Some(last) = self.last.get(&terminal)
            && last.session == session
            && last.state == to
            && (!last.left || now.saturating_duration_since(last.at) < FLAP_WINDOW)
        {
            return false;
        }
        self.last.insert(
            terminal,
            Notified {
                session: session.to_owned(),
                state: to,
                at: now,
                left: false,
            },
        );
        true
    }

    /// Current tracker state of a terminal; leaving the notified state re-arms it.
    /// Hook reports are `authoritative`: they cannot flicker, so the next entry
    /// into the state notifies at once instead of after [`FLAP_WINDOW`].
    pub fn observe(&mut self, terminal: i64, state: AgentState, authoritative: bool) {
        let Some(last) = self.last.get_mut(&terminal) else {
            return;
        };
        if last.state == state {
            return;
        }
        if authoritative {
            self.last.remove(&terminal);
        } else {
            last.left = true;
        }
    }

    /// Drops terminals that no longer exist.
    pub fn retain(&mut self, mut live: impl FnMut(i64) -> bool) {
        self.last.retain(|terminal, _| live(*terminal));
    }
}

/// Notification state owned by the window: deduplication and workspace overrides.
#[derive(Default)]
pub struct Attention {
    pub dedup: Dedup,
    workspaces: HashMap<i64, WorkspaceNotify>,
}

impl Attention {
    pub fn load(store: &Store, workspaces: impl IntoIterator<Item = i64>) -> Self {
        let workspaces = workspaces
            .into_iter()
            .filter_map(|id| {
                let value = store.get(&WorkspaceNotify::store_key(id))?;
                Some((id, WorkspaceNotify::parse(&value)?))
            })
            .collect();
        Self {
            dedup: Dedup::default(),
            workspaces,
        }
    }

    pub fn workspace(&self, workspace: Option<i64>) -> WorkspaceNotify {
        workspace
            .and_then(|id| self.workspaces.get(&id).copied())
            .unwrap_or_default()
    }

    pub fn set_workspace(
        &mut self,
        store: &Store,
        workspace: i64,
        level: WorkspaceNotify,
    ) -> anyhow::Result<()> {
        let key = WorkspaceNotify::store_key(workspace);
        match level.as_str() {
            Some(value) => store.set(&key, value)?,
            None => store.unset(&key)?,
        }
        if level == WorkspaceNotify::Inherit {
            self.workspaces.remove(&workspace);
        } else {
            self.workspaces.insert(workspace, level);
        }
        Ok(())
    }
}

/// What a notification click should bring forward.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub terminal: i64,
    /// Workspace the terminal belonged to when notified; used if the terminal closed.
    pub workspace: Option<i64>,
}

impl Target {
    pub fn url(self) -> String {
        match self.workspace {
            Some(ws) => format!("{SCHEME}://focus?terminal={}&workspace={ws}", self.terminal),
            None => format!("{SCHEME}://focus?terminal={}", self.terminal),
        }
    }

    /// Parses a URL built by [`Target::url`]. Anything else, including other
    /// hosts, missing or malformed IDs and repeated keys, is rejected.
    pub fn parse(url: &str) -> Option<Self> {
        let query = url.strip_prefix(SCHEME)?.strip_prefix("://focus?")?;
        let (mut terminal, mut workspace) = (None, None);
        for pair in query.split('&') {
            let (key, value) = pair.split_once('=')?;
            let slot = match key {
                "terminal" => &mut terminal,
                "workspace" => &mut workspace,
                _ => continue,
            };
            if slot.is_some() {
                return None;
            }
            *slot = Some(value.parse::<i64>().ok()?);
        }
        Some(Self {
            terminal: terminal?,
            workspace,
        })
    }
}

/// Where a click lands, given the open workspaces as (workspace ID, terminal IDs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    /// The terminal is still open (possibly moved to another workspace).
    Terminal(i64),
    /// The terminal closed; show its workspace (index into the open list).
    Workspace(usize),
    /// Neither exists any more: only bring the window forward.
    Window,
}

pub fn resolve<'a>(target: Target, open: impl IntoIterator<Item = (i64, &'a [i64])>) -> Focus {
    let mut workspace = None;
    for (index, (id, terminals)) in open.into_iter().enumerate() {
        if terminals.contains(&target.terminal) {
            return Focus::Terminal(target.terminal);
        }
        if workspace.is_none() && Some(id) == target.workspace {
            workspace = Some(index);
        }
    }
    workspace.map_or(Focus::Window, Focus::Workspace)
}

#[cfg(test)]
mod tests {
    use super::*;
    use AgentState::*;

    fn prefs() -> NotifyPrefs {
        NotifyPrefs::default()
    }

    #[test]
    fn only_attention_states_notify_by_default() {
        for state in [Waiting, Done, Error] {
            assert!(wants(prefs(), WorkspaceNotify::Inherit, state), "{state:?}");
        }
        for state in [Idle, Running] {
            assert!(
                !wants(prefs(), WorkspaceNotify::Inherit, state),
                "{state:?}"
            );
        }
    }

    #[test]
    fn global_kinds_filter_transitions() {
        let p = NotifyPrefs {
            done: false,
            ..prefs()
        };
        assert!(!wants(p, WorkspaceNotify::Inherit, Done));
        assert!(wants(p, WorkspaceNotify::Inherit, Waiting));
        let p = NotifyPrefs {
            waiting: false,
            error: false,
            ..prefs()
        };
        assert!(!wants(p, WorkspaceNotify::Inherit, Waiting));
        assert!(!wants(p, WorkspaceNotify::Inherit, Error));
        assert!(wants(p, WorkspaceNotify::Inherit, Done));
    }

    #[test]
    fn quiet_mode_silences_everything() {
        let p = NotifyPrefs {
            quiet: true,
            ..prefs()
        };
        for ws in WorkspaceNotify::ALL {
            for state in [Waiting, Done, Error] {
                assert!(!wants(p, ws, state), "{ws:?} {state:?}");
            }
        }
    }

    #[test]
    fn quiet_mode_is_off_for_existing_preferences() {
        let saved: NotifyPrefs =
            serde_json::from_str(r#"{"done":true,"waiting":false,"error":true}"#).unwrap();
        assert!(!saved.quiet);
        assert!(!NotifyPrefs::default().quiet);
    }

    #[test]
    fn workspace_overrides_only_make_a_workspace_quieter() {
        assert!(!wants(prefs(), WorkspaceNotify::AttentionOnly, Done));
        assert!(wants(prefs(), WorkspaceNotify::AttentionOnly, Waiting));
        assert!(wants(prefs(), WorkspaceNotify::AttentionOnly, Error));
        for state in [Waiting, Done, Error] {
            assert!(!wants(prefs(), WorkspaceNotify::Off, state));
        }
        let no_waiting = NotifyPrefs {
            waiting: false,
            ..prefs()
        };
        assert!(!wants(no_waiting, WorkspaceNotify::AttentionOnly, Waiting));
    }

    #[test]
    fn workspace_override_values_round_trip() {
        for level in WorkspaceNotify::ALL {
            let parsed = level.as_str().map_or(WorkspaceNotify::Inherit, |v| {
                WorkspaceNotify::parse(v).unwrap()
            });
            assert_eq!(parsed, level);
        }
        assert_eq!(WorkspaceNotify::parse("loud"), None);
    }

    #[test]
    fn workspace_overrides_persist() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("t.db")).unwrap();
        let mut attention = Attention::default();
        attention
            .set_workspace(&store, 7, WorkspaceNotify::Off)
            .unwrap();
        attention
            .set_workspace(&store, 8, WorkspaceNotify::AttentionOnly)
            .unwrap();
        let loaded = Attention::load(&store, [7, 8, 9]);
        assert_eq!(loaded.workspace(Some(7)), WorkspaceNotify::Off);
        assert_eq!(loaded.workspace(Some(8)), WorkspaceNotify::AttentionOnly);
        assert_eq!(loaded.workspace(Some(9)), WorkspaceNotify::Inherit);
        assert_eq!(loaded.workspace(None), WorkspaceNotify::Inherit);
        attention
            .set_workspace(&store, 7, WorkspaceNotify::Inherit)
            .unwrap();
        assert_eq!(store.get(&WorkspaceNotify::store_key(7)), None);
        assert_eq!(attention.workspace(Some(7)), WorkspaceNotify::Inherit);
    }

    #[test]
    fn same_state_is_notified_once_while_the_agent_stays_in_it() {
        let mut dedup = Dedup::default();
        let t0 = Instant::now();
        assert!(dedup.admit(1, "claude:session:a", Waiting, t0));
        // Hook and screen fallback report the same change; scans keep seeing it.
        dedup.observe(1, Waiting, false);
        assert!(!dedup.admit(1, "claude:session:a", Waiting, t0));
        let later = t0 + FLAP_WINDOW * 30;
        dedup.observe(1, Waiting, false);
        assert!(!dedup.admit(1, "claude:session:a", Waiting, later));
    }

    #[test]
    fn leaving_the_state_rearms_after_the_flap_window() {
        let mut dedup = Dedup::default();
        let t0 = Instant::now();
        assert!(dedup.admit(1, "s", Done, t0));
        dedup.observe(1, Running, false);
        // A screen flicker straight back is still the same transition.
        assert!(!dedup.admit(1, "s", Done, t0 + Duration::from_secs(2)));
        // A later turn that finishes again is a new one.
        assert!(dedup.admit(1, "s", Done, t0 + FLAP_WINDOW));
    }

    #[test]
    fn hook_reported_turns_rearm_immediately() {
        let mut dedup = Dedup::default();
        let t0 = Instant::now();
        assert!(dedup.admit(1, "s", Done, t0));
        dedup.observe(1, Done, true);
        assert!(!dedup.admit(1, "s", Done, t0));
        dedup.observe(1, Running, true);
        assert!(dedup.admit(1, "s", Done, t0 + Duration::from_secs(1)));
    }

    #[test]
    fn a_different_state_session_or_terminal_is_a_new_transition() {
        let mut dedup = Dedup::default();
        let t0 = Instant::now();
        assert!(dedup.admit(1, "s", Waiting, t0));
        assert!(dedup.admit(1, "s", Error, t0));
        assert!(dedup.admit(1, "other", Error, t0));
        assert!(dedup.admit(2, "other", Error, t0));
    }

    #[test]
    fn closed_terminals_are_forgotten() {
        let mut dedup = Dedup::default();
        let t0 = Instant::now();
        assert!(dedup.admit(1, "s", Done, t0));
        assert!(dedup.admit(2, "s", Done, t0));
        dedup.retain(|id| id == 2);
        assert!(dedup.admit(1, "s", Done, t0));
        assert!(!dedup.admit(2, "s", Done, t0));
        // Observing an unknown terminal is harmless.
        dedup.observe(99, Running, true);
    }

    #[test]
    fn session_keys_prefer_the_hook_session() {
        assert_eq!(
            session_key(Some("claude"), Some("abc"), Some(42)),
            "claude:session:abc"
        );
        assert_eq!(session_key(Some("codex"), None, Some(42)), "codex:pid:42");
        assert_eq!(session_key(None, None, None), "agent");
    }

    #[test]
    fn target_urls_round_trip() {
        for target in [
            Target {
                terminal: 12,
                workspace: Some(3),
            },
            Target {
                terminal: 12,
                workspace: None,
            },
        ] {
            assert_eq!(Target::parse(&target.url()), Some(target));
        }
        assert_eq!(
            Target::parse("telar://focus?workspace=3&terminal=12&extra=1"),
            Some(Target {
                terminal: 12,
                workspace: Some(3)
            })
        );
    }

    #[test]
    fn foreign_or_malformed_urls_are_rejected() {
        for url in [
            "",
            "telar://focus",
            "telar://focus?",
            "telar://open?terminal=1",
            "https://focus?terminal=1",
            "telar://focus?terminal=x",
            "telar://focus?terminal=1&terminal=2",
            "telar://focus?workspace=1",
            "telar://focus?terminal",
        ] {
            assert_eq!(Target::parse(url), None, "{url}");
        }
    }

    #[test]
    fn targets_resolve_to_open_terminals_then_workspaces_then_the_window() {
        let a = [10, 11];
        let b = [20];
        let open = || [(1, &a[..]), (2, &b[..])];
        let target = |terminal, workspace| Target {
            terminal,
            workspace,
        };
        assert_eq!(resolve(target(20, Some(2)), open()), Focus::Terminal(20));
        // Moved terminal: its current workspace wins over the recorded one.
        assert_eq!(resolve(target(11, Some(2)), open()), Focus::Terminal(11));
        // Closed terminal: fall back to its workspace.
        assert_eq!(resolve(target(12, Some(2)), open()), Focus::Workspace(1));
        // Closed workspace or unknown everything: only the window.
        assert_eq!(resolve(target(30, Some(3)), open()), Focus::Window);
        assert_eq!(resolve(target(30, None), open()), Focus::Window);
        assert_eq!(resolve(target(30, None), []), Focus::Window);
    }
}
