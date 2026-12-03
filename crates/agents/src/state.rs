//! Per-terminal agent state machine fed by process detection, hooks and screen heuristics.

use std::time::{Duration, Instant};

use serde_json::Value;

use crate::registry::AgentDef;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentState {
    /// Agent open, waiting for a new prompt.
    Idle,
    /// Working on a task.
    Running,
    /// Needs the user (permission, question, choice).
    Waiting,
    /// Finished a turn and the user hasn't looked yet.
    Done,
    Error,
}

impl AgentState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Running => "working",
            Self::Waiting => "awaiting input",
            Self::Done => "done",
            Self::Error => "error",
        }
    }

    pub fn needs_attention(self) -> bool {
        matches!(self, Self::Waiting | Self::Done | Self::Error)
    }
}

#[derive(Clone, Debug)]
pub struct SubAgent {
    /// tool_use_id or agent_id
    pub key: String,
    pub agent_id: Option<String>,
    pub label: String,
    pub kind: Option<String>,
    pub running: bool,
    pub started: Instant,
    pub finished: Option<Instant>,
}

#[derive(Clone, Debug)]
pub struct AgentTracker {
    pub agent_id: Option<String>,
    pub pid: Option<u32>,
    pub state: AgentState,
    /// Short context: current tool, notification text...
    pub detail: Option<String>,
    pub subagents: Vec<SubAgent>,
    /// Hooks are authoritative once one has been received for the current agent session.
    pub hooks_active: bool,
    pub since: Instant,
}

impl Default for AgentTracker {
    fn default() -> Self {
        Self {
            agent_id: None,
            pid: None,
            state: AgentState::Idle,
            detail: None,
            subagents: vec![],
            hooks_active: false,
            since: Instant::now(),
        }
    }
}

/// Subagents that finished more than this long ago are hidden.
const SUBAGENT_LINGER: Duration = Duration::from_secs(120);

impl AgentTracker {
    fn set_state(&mut self, s: AgentState) -> bool {
        if self.state != s {
            self.state = s;
            self.since = Instant::now();
            true
        } else {
            false
        }
    }

    /// Result of the periodic process scan. Returns true if something changed.
    pub fn on_detect(&mut self, found: Option<(&str, u32)>) -> bool {
        match (found, self.agent_id.as_deref()) {
            (Some((id, pid)), Some(cur)) if cur == id => {
                self.pid = Some(pid);
                false
            }
            (Some((id, pid)), _) => {
                *self = Self { agent_id: Some(id.into()), pid: Some(pid), ..Self::default() };
                true
            }
            (None, Some(_)) => {
                *self = Self::default();
                true
            }
            (None, None) => false,
        }
    }

    /// Event delivered by `telar-hook`. `source` = "claude" | "codex" | "opencode".
    pub fn on_hook(&mut self, source: &str, ev: &Value) -> bool {
        self.hooks_active = true;
        if self.agent_id.is_none() {
            self.agent_id = Some(source.to_string());
        }
        match source {
            "claude" => self.on_claude(ev),
            "codex" => self.on_codex(ev),
            "opencode" => self.on_opencode(ev),
            _ => false,
        }
    }

    fn on_claude(&mut self, ev: &Value) -> bool {
        let name = ev["hook_event_name"].as_str().unwrap_or_default();
        let tool = ev["tool_name"].as_str().unwrap_or_default();
        let is_task = matches!(tool, "Task" | "Agent");
        match name {
            "SessionStart" => {
                self.subagents.clear();
                self.detail = None;
                self.set_state(AgentState::Idle);
            }
            "UserPromptSubmit" => {
                self.detail = None;
                self.set_state(AgentState::Running);
            }
            "PreToolUse" => {
                self.detail = Some(tool.to_string()).filter(|t| !t.is_empty());
                if is_task {
                    let input = &ev["tool_input"];
                    self.subagents.push(SubAgent {
                        key: ev["tool_use_id"].as_str().map(Into::into).unwrap_or_else(|| format!("task-{}", self.subagents.len())),
                        agent_id: None,
                        label: input["description"].as_str().unwrap_or("sub-agente").to_string(),
                        kind: input["subagent_type"].as_str().map(Into::into),
                        running: true,
                        started: Instant::now(),
                        finished: None,
                    });
                }
                self.set_state(AgentState::Running);
            }
            "PostToolUse" => {
                if is_task
                    && let Some(id) = ev["tool_use_id"].as_str() {
                        self.finish_subagent(|s| s.key == id);
                    }
                self.set_state(AgentState::Running);
            }
            "SubagentStart" => {
                let id = ev["agent_id"].as_str().unwrap_or_default().to_string();
                let kind = ev["agent_type"].as_str().map(String::from);
                if let Some(s) = self.subagents.iter_mut().find(|s| s.running && s.agent_id.is_none()) {
                    s.agent_id = Some(id);
                    if s.kind.is_none() {
                        s.kind = kind;
                    }
                } else {
                    self.subagents.push(SubAgent {
                        key: id.clone(),
                        agent_id: Some(id),
                        label: kind.clone().unwrap_or_else(|| "sub-agente".into()),
                        kind,
                        running: true,
                        started: Instant::now(),
                        finished: None,
                    });
                }
            }
            "SubagentStop" => {
                let id = ev["agent_id"].as_str().map(String::from);
                let matched = id.as_ref().is_some_and(|id| self.finish_subagent(|s| s.agent_id.as_deref() == Some(id)));
                if !matched {
                    self.finish_subagent(|s| s.running);
                }
            }
            "PermissionRequest" => {
                self.detail = Some(format!("permission: {tool}")).filter(|_| !tool.is_empty());
                self.set_state(AgentState::Waiting);
            }
            "StopFailure" => {
                self.detail = ev["error"].as_str().map(Into::into);
                self.set_state(AgentState::Error);
            }
            "Notification" => {
                self.detail = ev["message"].as_str().map(Into::into);
                self.set_state(AgentState::Waiting);
            }
            "Stop" => {
                self.detail = None;
                for s in self.subagents.iter_mut().filter(|s| s.running) {
                    s.running = false;
                    s.finished = Some(Instant::now());
                }
                self.set_state(AgentState::Done);
            }
            "SessionEnd" => {
                *self = Self::default();
            }
            _ => return false,
        }
        true
    }

    fn on_codex(&mut self, ev: &Value) -> bool {
        match ev["type"].as_str().unwrap_or_default() {
            "agent-turn-complete" => {
                self.detail = ev["last-assistant-message"].as_str().map(|s| s.chars().take(80).collect());
                self.set_state(AgentState::Done)
            }
            "approval-requested" => self.set_state(AgentState::Waiting),
            _ => false,
        }
    }

    fn on_opencode(&mut self, ev: &Value) -> bool {
        match ev["type"].as_str().unwrap_or_default() {
            "session.idle" => self.set_state(AgentState::Done),
            "session.busy" | "message.updated" | "tool.execute.before" => self.set_state(AgentState::Running),
            "permission.updated" | "permission.asked" => self.set_state(AgentState::Waiting),
            "session.error" => self.set_state(AgentState::Error),
            _ => false,
        }
    }

    fn finish_subagent(&mut self, pred: impl Fn(&SubAgent) -> bool) -> bool {
        if let Some(s) = self.subagents.iter_mut().find(|s| s.running && pred(s)) {
            s.running = false;
            s.finished = Some(Instant::now());
            true
        } else {
            false
        }
    }

    /// Screen-based fallback for agents without hooks (or before the first hook).
    pub fn on_screen(&mut self, def: &AgentDef, tail: &[String], since_output: Duration) -> bool {
        if self.hooks_active {
            return false;
        }
        let recent: Vec<&String> = tail.iter().rev().take(14).collect();
        let has = |pats: &[String]| pats.iter().any(|p| recent.iter().any(|l| l.contains(p.as_str())));
        let next = if has(&def.waiting_patterns) {
            AgentState::Waiting
        } else if has(&def.busy_patterns) || since_output < Duration::from_millis(1500) {
            AgentState::Running
        } else if self.state == AgentState::Running {
            AgentState::Done
        } else {
            self.state
        };
        self.set_state(next)
    }

    /// The user looked at / typed into the terminal.
    pub fn acknowledge(&mut self) -> bool {
        if self.state == AgentState::Done {
            self.set_state(AgentState::Idle)
        } else {
            false
        }
    }

    pub fn visible_subagents(&self) -> impl Iterator<Item = &SubAgent> {
        self.subagents.iter().filter(|s| s.running || s.finished.is_some_and(|f| f.elapsed() < SUBAGENT_LINGER))
    }

    pub fn running_subagents(&self) -> usize {
        self.subagents.iter().filter(|s| s.running).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::Registry;
    use serde_json::json;

    #[test]
    fn claude_lifecycle_with_subagents() {
        let mut t = AgentTracker::default();
        t.on_detect(Some(("claude", 10)));
        t.on_hook("claude", &json!({"hook_event_name":"UserPromptSubmit"}));
        assert_eq!(t.state, AgentState::Running);
        t.on_hook("claude", &json!({"hook_event_name":"PreToolUse","tool_name":"Task","tool_use_id":"tu1",
            "tool_input":{"description":"Find tests","subagent_type":"Explore"}}));
        t.on_hook("claude", &json!({"hook_event_name":"SubagentStart","agent_id":"a1","agent_type":"Explore"}));
        assert_eq!(t.running_subagents(), 1);
        assert_eq!(t.subagents[0].label, "Find tests");
        t.on_hook("claude", &json!({"hook_event_name":"SubagentStop","agent_id":"a1"}));
        assert_eq!(t.running_subagents(), 0);
        t.on_hook("claude", &json!({"hook_event_name":"Notification","message":"Claude needs your permission to use Bash"}));
        assert_eq!(t.state, AgentState::Waiting);
        t.on_hook("claude", &json!({"hook_event_name":"Stop"}));
        assert_eq!(t.state, AgentState::Done);
        assert!(t.acknowledge());
        assert_eq!(t.state, AgentState::Idle);
        assert_eq!(t.visible_subagents().count(), 1);
    }

    #[test]
    fn detection_resets() {
        let mut t = AgentTracker::default();
        assert!(t.on_detect(Some(("codex", 5))));
        assert!(!t.on_detect(Some(("codex", 5))));
        assert!(t.on_detect(None));
        assert!(t.agent_id.is_none());
    }

    #[test]
    fn screen_heuristics() {
        let reg = Registry::builtin();
        let def = reg.get("opencode").unwrap();
        let mut t = AgentTracker::default();
        t.on_detect(Some(("opencode", 1)));
        t.on_screen(def, &["Working...".into()], Duration::from_secs(5));
        assert_eq!(t.state, AgentState::Running);
        t.on_screen(def, &["> ".into()], Duration::from_secs(5));
        assert_eq!(t.state, AgentState::Done);
        t.on_screen(def, &["Permission required".into()], Duration::from_secs(5));
        assert_eq!(t.state, AgentState::Waiting);
    }
}
