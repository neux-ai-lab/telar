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

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AgentUsage {
    pub context: Option<f64>,
    pub context_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cached_input_tokens: Option<u64>,
    pub context_capacity: Option<u64>,
    pub session_tokens: Option<u64>,
    pub session_input_tokens: Option<u64>,
    pub session_output_tokens: Option<u64>,
    pub model: Option<String>,
    pub cost_usd: Option<f64>,
    pub one_day: Option<Quota>,
    pub five_hour: Option<Quota>,
    pub seven_day: Option<Quota>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quota {
    pub remaining: f64,
    pub resets_at: Option<u64>,
}

fn valid_percent(value: &Value) -> Option<f64> {
    value.as_f64().filter(|v| (0.0..=100.0).contains(v))
}

impl AgentUsage {
    fn update(&mut self, ev: &Value) {
        let quota = |name: &str| {
            Some(Quota {
                remaining: 100.0 - valid_percent(&ev[name]["used_percentage"])?,
                resets_at: ev[name]["resets_at"].as_u64(),
            })
        };
        if let Some(percent) = valid_percent(&ev["context_remaining"]) {
            self.context = Some(percent);
        }
        if let Some(tokens) = ev["context_tokens"].as_u64() {
            self.context_tokens = Some(tokens);
        }
        if let Some(tokens) = ev["output_tokens"].as_u64() {
            self.output_tokens = Some(tokens);
        }
        if let Some(tokens) = ev["cached_input_tokens"].as_u64() {
            self.cached_input_tokens = Some(tokens);
        }
        if let Some(cap) = ev["context_capacity"].as_u64().filter(|v| *v != 0) {
            self.context_capacity = Some(cap);
        }
        if let Some(tokens) = ev["session_tokens"].as_u64() {
            self.session_tokens = Some(tokens);
        }
        if let Some(tokens) = ev["session_input_tokens"].as_u64() {
            self.session_input_tokens = Some(tokens);
        }
        if let Some(tokens) = ev["session_output_tokens"].as_u64() {
            self.session_output_tokens = Some(tokens);
        }
        let model = ev["model"]
            .as_str()
            .or_else(|| ev["model"]["display_name"].as_str());
        if let Some(model) = model.filter(|s| valid_label(s, 128)) {
            self.model = Some(model.into());
        }
        if let Some(cost) = ev["cost_usd"]
            .as_f64()
            .filter(|n| n.is_finite() && *n >= 0.0)
        {
            self.cost_usd = Some(cost);
        }
        self.five_hour = quota("five_hour").or(self.five_hour);
        self.one_day = quota("one_day").or(self.one_day);
        self.seven_day = quota("seven_day").or(self.seven_day);
    }
}

/// First line of the agent's final reply, short enough for a notification.
fn last_message(ev: &Value) -> Option<String> {
    let text = ev["last_assistant_message"]
        .as_str()
        .or_else(|| ev["last-assistant-message"].as_str())?;
    let line = text.lines().map(str::trim).find(|l| !l.is_empty())?;
    let mut short: String = line.chars().filter(|c| !c.is_control()).take(120).collect();
    if line.chars().count() > 120 {
        short.push('…');
    }
    Some(short)
}

/// Whether a Claude notification is a question. Claude also sends one after a
/// minute at an idle prompt, and others that only inform.
fn asks_user(ev: &Value) -> bool {
    match ev["notification_type"].as_str() {
        Some(kind) => !matches!(
            kind,
            "idle_prompt" | "auth_success" | "elicitation_complete" | "elicitation_response"
        ),
        // Older versions send only the text.
        None => ev["message"].as_str() != Some("Claude is waiting for your input"),
    }
}

fn valid_label(value: &str, max: usize) -> bool {
    !value.is_empty() && value.len() <= max && !value.chars().any(char::is_control)
}

fn observe_name(items: &mut Vec<String>, name: Option<&str>, max_len: usize) {
    if let Some(name) = name.filter(|s| valid_label(s, max_len))
        && items.len() < 64
        && !items.iter().any(|value| value == name)
    {
        items.push(name.to_owned());
    }
}

fn tool_activity(tool: &str) -> &'static str {
    match tool.to_ascii_lowercase().as_str() {
        "bash" | "shell" | "exec_command" | "run_command" => "Running a command",
        "read" | "read_file" => "Reading",
        "edit" | "write" | "apply_patch" | "multiedit" | "notebookedit" => "Editing",
        "glob" | "grep" | "search" | "websearch" | "webfetch" => "Searching",
        "task" | "agent" => "Delegating",
        _ => "Using a tool",
    }
}

#[derive(Clone, Debug)]
pub struct AgentTracker {
    pub agent_id: Option<String>,
    pub pid: Option<u32>,
    pub state: AgentState,
    /// The user went to this agent since it got into `state`.
    pub seen: bool,
    /// Short context: current tool, notification text...
    pub detail: Option<String>,
    pub reported_cwd: Option<std::path::PathBuf>,
    pub activity: Option<&'static str>,
    pub usage: AgentUsage,
    pub observed_skills: Vec<String>,
    pub loaded_rules: Vec<String>,
    session_id: Option<String>,
    pub subagents: Vec<SubAgent>,
    pub omitted_subagents: usize,
    /// Successful file edit/write hooks observed in this session (not a Git diff).
    pub touched_files: Vec<String>,
    pub last_hook: Option<String>,
    /// Hooks are authoritative once one has been received for the current agent session.
    pub hooks_active: bool,
    /// Claude's status-line refreshes report quota/usage and redraw the terminal,
    /// but are not evidence that a turn started or completed.
    usage_statusline_active: bool,
    last_hook_at: Option<Instant>,
    pub since: Instant,
}

impl Default for AgentTracker {
    fn default() -> Self {
        Self {
            agent_id: None,
            pid: None,
            state: AgentState::Idle,
            seen: false,
            detail: None,
            reported_cwd: None,
            activity: None,
            usage: AgentUsage::default(),
            observed_skills: vec![],
            loaded_rules: vec![],
            session_id: None,
            subagents: vec![],
            omitted_subagents: 0,
            touched_files: vec![],
            last_hook: None,
            hooks_active: false,
            usage_statusline_active: false,
            last_hook_at: None,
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
            self.seen = false;
            self.since = Instant::now();
            true
        } else {
            false
        }
    }

    /// Result of the periodic process scan. Returns true if something changed.
    pub fn on_detect(&mut self, found: Option<(&str, u32)>) -> bool {
        match (found, self.agent_id.as_deref()) {
            (Some((id, pid)), Some(cur))
                if cur == id && self.pid.is_none_or(|current| current == pid) =>
            {
                self.pid = Some(pid);
                false
            }
            (Some((id, pid)), _) => {
                let usage_statusline_active =
                    self.agent_id.as_deref() == Some(id) && self.usage_statusline_active;
                *self = Self {
                    agent_id: Some(id.into()),
                    pid: Some(pid),
                    usage_statusline_active,
                    ..Self::default()
                };
                true
            }
            (None, Some(_)) => {
                *self = Self::default();
                true
            }
            (None, None) => false,
        }
    }

    /// Usage read by Telar itself (an agent's own log), not sent by a hook.
    /// Returns whether anything shown changed.
    pub fn apply_usage(&mut self, ev: &Value) -> bool {
        let before = self.usage.clone();
        self.usage.update(ev);
        self.usage != before
    }

    pub fn session_id(&self) -> Option<&str> {
        self.session_id.as_deref()
    }

    /// Event delivered by `telar-hook`. `source` = "claude" | "codex" | "opencode".
    pub fn on_hook(&mut self, source: &str, ev: &Value) -> bool {
        let hook = ev["hook_event_name"].as_str().unwrap_or_default();
        let kind = ev["type"].as_str().unwrap_or_default();
        let recognized = match source {
            "claude" => matches!(
                ev["hook_event_name"].as_str(),
                Some(
                    "SessionStart"
                        | "UserPromptSubmit"
                        | "PreToolUse"
                        | "PostToolUse"
                        | "SubagentStart"
                        | "SubagentStop"
                        | "PermissionRequest"
                        | "StopFailure"
                        | "Notification"
                        | "Stop"
                        | "SessionEnd"
                        | "TelarUsage"
                        | "InstructionsLoaded"
                )
            ),
            "codex" => {
                matches!(
                    hook,
                    "SessionStart"
                        | "UserPromptSubmit"
                        | "PreToolUse"
                        | "PostToolUse"
                        | "PermissionRequest"
                        | "Stop"
                        | "SessionEnd"
                ) || matches!(
                    ev["type"].as_str(),
                    Some("agent-turn-complete" | "approval-requested")
                )
            }
            "opencode" => matches!(
                ev["type"].as_str(),
                Some(
                    "session.started"
                        | "session.ended"
                        | "session.idle"
                        | "session.busy"
                        | "session.error"
                        | "permission.updated"
                        | "permission.asked"
                        | "tool.execute.before"
                        | "tool.execute.after"
                        | "usage.step"
                )
            ),
            _ => false,
        };
        if !recognized
            || self
                .agent_id
                .as_deref()
                .is_some_and(|id| matches!(id, "claude" | "codex" | "opencode") && id != source)
        {
            return false;
        }
        let session = ev["session_id"]
            .as_str()
            .or_else(|| ev["thread-id"].as_str())
            .filter(|id| !id.is_empty() && id.len() <= 256);
        if (matches!(hook, "TelarUsage" | "InstructionsLoaded") || kind == "usage.step")
            && session.is_none()
        {
            return false;
        }
        if hook == "SessionStart" || kind == "session.started" {
            if session.is_none() || self.session_id() != session || self.hooks_active {
                let (agent_id, pid, usage_statusline_active) =
                    (self.agent_id.take(), self.pid, self.usage_statusline_active);
                *self = Self {
                    agent_id,
                    pid,
                    usage_statusline_active,
                    ..Self::default()
                };
            }
        } else if let (Some(current), Some(incoming)) = (self.session_id.as_deref(), session)
            && current != incoming
        {
            return false;
        }
        if self.session_id.is_none() {
            self.session_id = session.map(str::to_owned);
        }
        if let Some(cwd) = ev["cwd"].as_str().filter(|s| s.len() <= 4096) {
            let path = std::path::Path::new(cwd);
            if path.is_absolute() && !cwd.chars().any(char::is_control) {
                self.reported_cwd = Some(path.to_path_buf());
            }
        }
        if hook == "TelarUsage" {
            // Claude's status line is a complete snapshot. Null context
            // metrics after compaction must not keep showing stale values.
            self.usage = AgentUsage::default();
        }
        self.usage.update(ev);
        if hook == "InstructionsLoaded" {
            observe_name(
                &mut self.loaded_rules,
                ev["file_path"]
                    .as_str()
                    .filter(|path| std::path::Path::new(path).is_absolute()),
                2048,
            );
        }
        if hook == "PostToolUse" && ev["tool_name"] == "Skill" && ev["is_error"] != true {
            observe_name(
                &mut self.observed_skills,
                ev["tool_input"]["skill"].as_str(),
                128,
            );
        }
        if kind == "tool.execute.after" && ev["tool_name"] == "skill" {
            observe_name(&mut self.observed_skills, ev["skill"].as_str(), 128);
        }
        if matches!(hook, "TelarUsage" | "InstructionsLoaded") || kind == "usage.step" {
            if self.agent_id.is_none() {
                self.agent_id = Some(source.to_owned());
            }
            if hook == "TelarUsage" {
                self.usage_statusline_active = true;
            }
            return true;
        }
        match (hook, kind) {
            ("PreToolUse", _) | (_, "tool.execute.before") => {
                self.activity = Some(tool_activity(ev["tool_name"].as_str().unwrap_or_default()));
            }
            (
                "PostToolUse" | "UserPromptSubmit" | "PermissionRequest" | "Stop" | "StopFailure"
                | "Notification",
                _,
            )
            | (
                _,
                "tool.execute.after"
                | "session.idle"
                | "session.error"
                | "permission.asked"
                | "permission.updated"
                | "agent-turn-complete"
                | "approval-requested",
            ) => {
                self.activity = None;
            }
            _ => {}
        }
        // Keep only recent completed subagents; running work remains visible.
        self.subagents
            .retain(|s| s.running || s.finished.is_some_and(|f| f.elapsed() < SUBAGENT_LINGER));
        self.hooks_active = true;
        self.last_hook_at = Some(Instant::now());
        self.last_hook = ev["hook_event_name"]
            .as_str()
            .or_else(|| ev["type"].as_str())
            .map(String::from);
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

    fn record_subagent(&mut self, subagent: SubAgent) {
        if self.subagents.iter().any(|s| s.key == subagent.key) {
            return;
        }
        if self.subagents.len() >= 256 {
            if let Some(completed) = self.subagents.iter().position(|s| !s.running) {
                self.subagents.remove(completed);
            } else {
                self.omitted_subagents = self.omitted_subagents.saturating_add(1);
                return;
            }
        }
        self.subagents.push(subagent);
    }

    fn on_claude(&mut self, ev: &Value) -> bool {
        let name = ev["hook_event_name"].as_str().unwrap_or_default();
        let tool = ev["tool_name"].as_str().unwrap_or_default();
        let is_task = matches!(tool, "Task" | "Agent");
        match name {
            "SessionStart" => {
                self.subagents.clear();
                self.omitted_subagents = 0;
                self.touched_files.clear();
                self.detail = None;
                self.set_state(AgentState::Idle);
            }
            "UserPromptSubmit" => {
                self.detail = None;
                self.set_state(AgentState::Running);
            }
            "PreToolUse" => {
                self.detail = Some(match ev["tool_input"]["file_path"].as_str() {
                    Some(path) => format!("{tool} · {path}"),
                    None => tool.to_string(),
                })
                .filter(|t| !t.is_empty());
                if is_task {
                    let input = &ev["tool_input"];
                    self.record_subagent(SubAgent {
                        key: ev["tool_use_id"]
                            .as_str()
                            .map(Into::into)
                            .unwrap_or_else(|| format!("task-{}", self.subagents.len())),
                        agent_id: None,
                        label: input["description"]
                            .as_str()
                            .unwrap_or("subagent")
                            .to_string(),
                        kind: input["subagent_type"].as_str().map(Into::into),
                        running: true,
                        started: Instant::now(),
                        finished: None,
                    });
                }
                self.set_state(AgentState::Running);
            }
            "PostToolUse" => {
                if matches!(tool, "Edit" | "Write" | "MultiEdit" | "NotebookEdit")
                    && ev["tool_response"]["is_error"] != true
                    && ev["is_error"] != true
                    && let Some(path) = ev["tool_input"]["file_path"]
                        .as_str()
                        .or_else(|| ev["tool_input"]["notebook_path"].as_str())
                    && !path.is_empty()
                    && !self.touched_files.iter().any(|p| p == path)
                {
                    if self.touched_files.len() == 128 {
                        self.touched_files.remove(0);
                    }
                    self.touched_files.push(path.to_string());
                }
                if is_task && let Some(id) = ev["tool_use_id"].as_str() {
                    self.finish_subagent(|s| s.key == id);
                }
                self.set_state(AgentState::Running);
            }
            "SubagentStart" => {
                let id = ev["agent_id"].as_str().unwrap_or_default().to_string();
                let kind = ev["agent_type"].as_str().map(String::from);
                if let Some(s) = self
                    .subagents
                    .iter_mut()
                    .find(|s| s.running && s.agent_id.is_none())
                {
                    s.agent_id = Some(id);
                    if s.kind.is_none() {
                        s.kind = kind;
                    }
                } else {
                    self.record_subagent(SubAgent {
                        key: id.clone(),
                        agent_id: Some(id),
                        label: kind.clone().unwrap_or_else(|| "subagent".into()),
                        kind,
                        running: true,
                        started: Instant::now(),
                        finished: None,
                    });
                }
            }
            "SubagentStop" => {
                let id = ev["agent_id"].as_str().map(String::from);
                if let Some(id) = id {
                    self.finish_subagent(|s| s.agent_id.as_deref() == Some(&id));
                } else if self.running_subagents() == 1 {
                    self.finish_subagent(|s| s.running);
                }
            }
            "PermissionRequest" => {
                self.detail = (!tool.is_empty()).then(|| format!("permission: {tool}"));
                self.set_state(AgentState::Waiting);
            }
            "StopFailure" => {
                self.detail = ev["error"].as_str().map(Into::into);
                self.set_state(AgentState::Error);
            }
            "Notification" if !asks_user(ev) => {
                // Idle at its prompt after an interrupted turn, which sends no
                // `Stop`. A finished turn stays finished.
                if self.state == AgentState::Running {
                    self.set_state(AgentState::Idle);
                }
            }
            "Notification" => {
                self.detail = ev["message"].as_str().map(Into::into);
                self.set_state(AgentState::Waiting);
            }
            "Stop" => {
                self.detail = last_message(ev);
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
        match ev["hook_event_name"].as_str().unwrap_or_default() {
            "SessionStart" => return self.set_state(AgentState::Idle),
            "UserPromptSubmit" | "PreToolUse" | "PostToolUse" => {
                return self.set_state(AgentState::Running);
            }
            "PermissionRequest" => return self.set_state(AgentState::Waiting),
            "Stop" => {
                self.detail = last_message(ev);
                return self.set_state(AgentState::Done);
            }
            "SessionEnd" => {
                *self = Self::default();
                return true;
            }
            _ => {}
        }
        match ev["type"].as_str().unwrap_or_default() {
            "agent-turn-complete" => {
                self.detail = last_message(ev);
                self.set_state(AgentState::Done)
            }
            "approval-requested" => self.set_state(AgentState::Waiting),
            _ => false,
        }
    }

    fn on_opencode(&mut self, ev: &Value) -> bool {
        match ev["type"].as_str().unwrap_or_default() {
            "session.started" => self.set_state(AgentState::Idle),
            "session.ended" => {
                *self = Self::default();
                true
            }
            "session.idle" => {
                // A finished turn ends any subagent whose result never arrived.
                let now = Instant::now();
                for s in self.subagents.iter_mut().filter(|s| s.running) {
                    s.running = false;
                    s.finished = Some(now);
                }
                self.set_state(AgentState::Done)
            }
            "tool.execute.before" => {
                let sub = &ev["subagent"];
                if let Some(key) = sub["key"].as_str().filter(|k| !k.is_empty()) {
                    self.record_subagent(SubAgent {
                        key: key.to_string(),
                        agent_id: None,
                        label: sub["description"]
                            .as_str()
                            .filter(|d| !d.is_empty())
                            .unwrap_or("subagent")
                            .to_string(),
                        kind: sub["subagent_type"].as_str().map(Into::into),
                        running: true,
                        started: Instant::now(),
                        finished: None,
                    });
                }
                self.set_state(AgentState::Running) || sub.is_object()
            }
            "tool.execute.after" => {
                let finished = ev["subagent_done"]
                    .as_str()
                    .is_some_and(|key| self.finish_subagent(|s| s.key == key));
                self.set_state(AgentState::Running) || finished
            }
            "session.busy" => self.set_state(AgentState::Running),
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
        let completion_only = def.hook.as_deref() == Some("codex");
        // The turn is over and the next one starts with a hook. What is left on
        // screen is the answer, which may well say "Approve".
        if completion_only && self.last_hook.as_deref() == Some("Stop") {
            return false;
        }
        if self.hooks_active
            && (!completion_only
                || self
                    .last_hook_at
                    .is_none_or(|hook| since_output >= hook.elapsed()))
        {
            return false;
        }
        let recent: Vec<&String> = tail.iter().rev().take(14).collect();
        let has = |pats: &[String]| {
            pats.iter()
                .any(|p| recent.iter().any(|l| l.contains(p.as_str())))
        };
        let next = if has(&def.waiting_patterns) {
            AgentState::Waiting
        } else if has(&def.busy_patterns)
            || (!self.hooks_active
                && !self.usage_statusline_active
                && since_output < Duration::from_millis(1500))
        {
            AgentState::Running
        } else if !self.hooks_active
            && !self.usage_statusline_active
            && self.state == AgentState::Running
        {
            AgentState::Done
        } else {
            self.state
        };
        self.set_state(next)
    }

    /// The user looked at / typed into the terminal.
    pub fn acknowledge(&mut self) -> bool {
        self.seen = true;
        if self.state == AgentState::Done {
            self.set_state(AgentState::Idle)
        } else {
            false
        }
    }

    pub fn visible_subagents(&self) -> impl Iterator<Item = &SubAgent> {
        self.subagents
            .iter()
            .filter(|s| s.running || s.finished.is_some_and(|f| f.elapsed() < SUBAGENT_LINGER))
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
    fn reports_session_rules_skills_and_model_without_counting_them_as_activity() {
        let mut tracker = AgentTracker::default();
        tracker.on_hook("claude", &json!({
            "hook_event_name":"InstructionsLoaded", "session_id":"s", "file_path":"/repo/CLAUDE.md"
        }));
        assert!(!tracker.hooks_active);
        tracker.on_hook(
            "claude",
            &json!({"hook_event_name":"SessionStart","session_id":"s"}),
        );
        assert_eq!(tracker.loaded_rules, ["/repo/CLAUDE.md"]);
        tracker.on_hook(
            "claude",
            &json!({
                "hook_event_name":"PostToolUse", "session_id":"s", "tool_name":"Skill",
                "tool_input":{"skill":"review"}
            }),
        );
        tracker.on_hook(
            "claude",
            &json!({
                "hook_event_name":"TelarUsage", "session_id":"s", "model":"Claude",
                "context_remaining":70, "context_tokens":300, "context_capacity":1000
            }),
        );
        assert_eq!(tracker.observed_skills, ["review"]);
        assert_eq!(tracker.usage.context_tokens, Some(300));
        assert_eq!(tracker.usage.model.as_deref(), Some("Claude"));
        tracker.on_hook(
            "claude",
            &json!({
                "hook_event_name":"TelarUsage", "session_id":"s", "context_remaining":null
            }),
        );
        assert_eq!(tracker.usage.context, None);
        assert_eq!(tracker.usage.context_tokens, None);
        assert_eq!(tracker.loaded_rules, ["/repo/CLAUDE.md"]);
    }

    #[test]
    fn status_line_data_is_optional_and_scoped_to_its_session() {
        let mut tracker = AgentTracker::default();
        tracker.on_detect(Some(("claude", 42)));
        tracker.on_hook(
            "claude",
            &serde_json::json!({
                "hook_event_name": "SessionStart", "session_id": "old", "cwd": "/old"
            }),
        );
        tracker.on_hook(
            "claude",
            &serde_json::json!({
                "hook_event_name": "TelarUsage", "session_id": "old", "context_remaining": 42,
                "five_hour": { "used_percentage": 80, "resets_at": 123 },
                "seven_day": { "used_percentage": -1 }
            }),
        );
        assert_eq!(tracker.usage.context, Some(42.0));
        assert_eq!(tracker.usage.five_hour.unwrap().remaining, 20.0);
        assert!(tracker.usage.seven_day.is_none());
        assert_eq!(
            tracker.reported_cwd.as_deref(),
            Some(std::path::Path::new("/old"))
        );
        tracker.on_hook(
            "claude",
            &serde_json::json!({
                "hook_event_name": "SessionStart", "session_id": "new", "cwd": "/new"
            }),
        );
        assert!(!tracker.on_hook("claude", &serde_json::json!({
            "hook_event_name": "TelarUsage", "session_id": "old", "cwd": "/old", "context_remaining": 42
        })));
        assert_eq!(tracker.usage, AgentUsage::default());
        assert_eq!(
            tracker.reported_cwd.as_deref(),
            Some(std::path::Path::new("/new"))
        );
        tracker.on_detect(None);
        assert!(tracker.reported_cwd.is_none());
    }

    #[test]
    fn codex_activity_exposes_a_tool_category_and_clears_on_permission() {
        let mut tracker = AgentTracker::default();
        tracker.on_hook(
            "codex",
            &serde_json::json!({
                "hook_event_name": "PreToolUse", "tool_name": "Bash", "cwd": "/repo",
                "tool_input": { "command": "example --token=secret" }
            }),
        );
        assert_eq!(tracker.activity, Some("Running a command"));
        assert_eq!(tracker.state, AgentState::Running);
        tracker.on_hook(
            "codex",
            &serde_json::json!({"hook_event_name": "PermissionRequest"}),
        );
        assert_eq!(tracker.activity, None);
        assert_eq!(tracker.state, AgentState::Waiting);
    }

    #[test]
    fn codex_user_prompt_marks_the_turn_running_before_first_tool_call() {
        let mut tracker = AgentTracker::default();
        tracker.on_detect(Some(("codex", 42)));
        assert_eq!(tracker.state, AgentState::Idle);
        tracker.on_hook(
            "codex",
            &serde_json::json!({"hook_event_name":"UserPromptSubmit", "session_id":"s1"}),
        );
        assert_eq!(tracker.state, AgentState::Running);
    }

    #[test]
    fn completion_only_hooks_do_not_disable_subsequent_codex_activity() {
        let registry = Registry::builtin();
        let definition = registry.get("codex").unwrap();
        let mut tracker = AgentTracker::default();
        tracker.on_detect(Some(("codex", 42)));
        tracker.on_hook("codex", &json!({"type":"agent-turn-complete"}));
        tracker.last_hook_at = Some(Instant::now() - Duration::from_secs(10));
        // Output older than completion must not override the authoritative hook.
        assert!(!tracker.on_screen(
            definition,
            &["Working (esc to interrupt)".into()],
            Duration::from_secs(20)
        ));
        assert_eq!(tracker.state, AgentState::Done);
        assert!(tracker.on_screen(
            definition,
            &["Working (esc to interrupt)".into()],
            Duration::from_secs(1)
        ));
        assert_eq!(tracker.state, AgentState::Running);
        // Mere quietness never substitutes for the next completion hook.
        tracker.on_screen(definition, &[">".into()], Duration::from_secs(5));
        assert_eq!(tracker.state, AgentState::Running);
    }

    #[test]
    fn subagent_metadata_is_bounded_and_unknown_stop_does_not_finish_another_agent() {
        let mut tracker = AgentTracker::default();
        for i in 0..1000 {
            tracker.on_hook("claude", &json!({"hook_event_name":"PreToolUse", "tool_name":"Agent", "tool_use_id":format!("tool-{i}")}));
        }
        assert_eq!(tracker.subagents.len(), 256);
        assert_eq!(tracker.omitted_subagents, 744);
        tracker.on_hook(
            "claude",
            &json!({"hook_event_name":"SubagentStop", "agent_id":"unknown"}),
        );
        assert_eq!(tracker.running_subagents(), 256);
        tracker.on_hook("claude", &json!({"hook_event_name":"SessionStart"}));
        assert_eq!(tracker.omitted_subagents, 0);
    }

    #[test]
    fn custom_agent_ids_can_use_a_builtin_hook_protocol() {
        let mut tracker = AgentTracker::default();
        tracker.on_detect(Some(("custom-claude", 42)));
        assert!(tracker.on_hook("claude", &json!({"hook_event_name":"UserPromptSubmit"})));
        assert_eq!(tracker.agent_id.as_deref(), Some("custom-claude"));
        assert_eq!(tracker.state, AgentState::Running);
    }

    #[test]
    fn foreign_or_unknown_hooks_do_not_override_current_agent() {
        let mut t = AgentTracker::default();
        t.on_detect(Some(("claude", 42)));
        assert!(!t.on_hook("codex", &json!({"type":"agent-turn-complete"})));
        assert!(!t.on_hook("claude", &json!({"hook_event_name":"Unknown"})));
        assert!(!t.on_hook("unknown", &json!({"type":"session.busy"})));
        assert_eq!(t.agent_id.as_deref(), Some("claude"));
        assert_eq!(t.state, AgentState::Idle);
        assert!(!t.hooks_active);
    }

    #[test]
    fn touched_files_only_include_successful_edit_hooks() {
        let mut tracker = AgentTracker::default();
        let mut event = json!({"hook_event_name":"PreToolUse", "tool_name":"Edit", "tool_input":{"file_path":"/repo/app.rs"}});
        tracker.on_hook("claude", &event);
        assert!(tracker.touched_files.is_empty());
        event["hook_event_name"] = json!("PostToolUse");
        tracker.on_hook("claude", &event);
        tracker.on_hook("claude", &event);
        assert_eq!(tracker.touched_files, ["/repo/app.rs"]);
        assert_eq!(tracker.last_hook.as_deref(), Some("PostToolUse"));
        event["tool_input"]["file_path"] = json!("/repo/failed.rs");
        event["tool_response"] = json!({"is_error":true});
        tracker.on_hook("claude", &event);
        assert_eq!(tracker.touched_files.len(), 1);
        event["tool_name"] = json!("Read");
        event["tool_response"] = json!({});
        tracker.on_hook("claude", &event);
        assert_eq!(tracker.touched_files.len(), 1);
        tracker.on_hook("claude", &json!({"hook_event_name":"SessionStart"}));
        assert!(tracker.touched_files.is_empty());
    }

    #[test]
    fn process_restart_clears_previous_session_details() {
        let mut tracker = AgentTracker::default();
        tracker.on_detect(Some(("claude", 10)));
        tracker.touched_files.push("old.rs".into());
        assert!(tracker.on_detect(Some(("claude", 11))));
        assert!(tracker.touched_files.is_empty());
        assert_eq!(tracker.pid, Some(11));
    }

    #[test]
    fn opencode_task_tool_tracks_subagents() {
        let mut t = AgentTracker::default();
        let ev = |v: Value| v;
        t.on_hook(
            "opencode",
            &ev(serde_json::json!({"type": "session.started", "session_id": "s1"})),
        );
        for key in ["c1", "c2"] {
            t.on_hook(
                "opencode",
                &ev(serde_json::json!({
                    "type": "tool.execute.before", "session_id": "s1", "tool_name": "task",
                    "subagent": {"key": key, "description": format!("explore {key}"), "subagent_type": "general"}
                })),
            );
        }
        assert_eq!(t.running_subagents(), 2);
        assert_eq!(t.subagents[0].label, "explore c1");
        assert_eq!(t.subagents[0].kind.as_deref(), Some("general"));
        // An unknown key does not finish another subagent.
        t.on_hook("opencode", &ev(serde_json::json!({"type": "tool.execute.after", "session_id": "s1", "tool_name": "task", "subagent_done": "zz"})));
        assert_eq!(t.running_subagents(), 2);
        t.on_hook("opencode", &ev(serde_json::json!({"type": "tool.execute.after", "session_id": "s1", "tool_name": "task", "subagent_done": "c1"})));
        assert_eq!(t.running_subagents(), 1);
        t.on_hook(
            "opencode",
            &ev(serde_json::json!({"type": "session.idle", "session_id": "s1"})),
        );
        assert_eq!(t.running_subagents(), 0);
        assert_eq!(t.visible_subagents().count(), 2);
    }

    #[test]
    fn claude_lifecycle_with_subagents() {
        let mut t = AgentTracker::default();
        t.on_detect(Some(("claude", 10)));
        t.on_hook("claude", &json!({"hook_event_name":"UserPromptSubmit"}));
        assert_eq!(t.state, AgentState::Running);
        t.on_hook(
            "claude",
            &json!({"hook_event_name":"PreToolUse","tool_name":"Task","tool_use_id":"tu1",
            "tool_input":{"description":"Find tests","subagent_type":"Explore"}}),
        );
        t.on_hook(
            "claude",
            &json!({"hook_event_name":"SubagentStart","agent_id":"a1","agent_type":"Explore"}),
        );
        assert_eq!(t.running_subagents(), 1);
        assert_eq!(t.subagents[0].label, "Find tests");
        t.on_hook(
            "claude",
            &json!({"hook_event_name":"SubagentStop","agent_id":"a1"}),
        );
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
    fn an_idle_claude_is_not_a_question() {
        let idle = [
            json!({"hook_event_name":"Notification","message":"Claude is waiting for your input"}),
            json!({"hook_event_name":"Notification","notification_type":"idle_prompt","message":"x"}),
        ];
        for idle in idle {
            let mut t = AgentTracker::default();
            t.on_hook("claude", &json!({"hook_event_name":"UserPromptSubmit"}));
            t.on_hook(
                "claude",
                &json!({"hook_event_name":"Stop","last_assistant_message":"All good"}),
            );
            t.on_hook("claude", &idle);
            assert_eq!(t.state, AgentState::Done);
            assert_eq!(t.detail.as_deref(), Some("All good"));
            t.acknowledge();
            t.on_hook("claude", &idle);
            assert_eq!(t.state, AgentState::Idle);
            // Interrupted with Esc: no `Stop` arrives.
            t.on_hook("claude", &json!({"hook_event_name":"UserPromptSubmit"}));
            t.on_hook("claude", &idle);
            assert_eq!(t.state, AgentState::Idle);
        }
        let mut t = AgentTracker::default();
        t.on_hook(
            "claude",
            &json!({"hook_event_name":"Notification","notification_type":"permission_prompt"}),
        );
        assert_eq!(t.state, AgentState::Waiting);
    }

    #[test]
    fn a_finished_codex_answer_is_not_read_as_a_question() {
        let reg = Registry::builtin();
        let def = reg.get("codex").unwrap();
        let mut t = AgentTracker::default();
        t.on_detect(Some(("codex", 1)));
        t.on_hook("codex", &json!({"hook_event_name":"UserPromptSubmit"}));
        t.on_hook("codex", &json!({"hook_event_name":"Stop"}));
        // Codex redraws after the hook.
        assert!(!t.on_screen(def, &["Approve the PR when ready".into()], Duration::ZERO));
        assert_eq!(t.state, AgentState::Done);
    }

    #[test]
    fn seen_lasts_until_the_state_changes() {
        let ask = json!({"hook_event_name":"PermissionRequest","tool_name":"Bash"});
        let mut t = AgentTracker::default();
        t.on_hook("claude", &ask);
        assert!(!t.seen);
        t.acknowledge();
        assert!(t.seen && t.state == AgentState::Waiting);
        t.on_hook("claude", &json!({"hook_event_name":"PostToolUse"}));
        t.on_hook("claude", &ask);
        assert!(!t.seen);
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

    #[test]
    fn claude_usage_statusline_refresh_does_not_look_like_turn_activity() {
        let reg = Registry::builtin();
        let def = reg.get("claude").unwrap();
        let mut tracker = AgentTracker::default();
        tracker.on_detect(Some(("claude", 1)));
        tracker.on_hook(
            "claude",
            &json!({"hook_event_name":"TelarUsage", "session_id":"s", "five_hour":{"used_percentage":20}}),
        );

        // Status-line reloads redraw usage/credits. They must not look like a
        // new turn followed by a completed turn just because output went quiet.
        assert!(!tracker.on_screen(
            def,
            &["12,345 tokens · 5h 20% used".into()],
            Duration::from_millis(100),
        ));
        assert_eq!(tracker.state, AgentState::Idle);
        assert!(!tracker.on_screen(
            def,
            &["12,345 tokens · 5h 20% used".into()],
            Duration::from_secs(5),
        ));
        assert_eq!(tracker.state, AgentState::Idle);

        // Explicit work indicators remain useful when status-line reporting is on.
        assert!(tracker.on_screen(
            def,
            &["esc to interrupt · thinking".into()],
            Duration::from_secs(5),
        ));
        assert_eq!(tracker.state, AgentState::Running);
    }
}
