use std::path::PathBuf;

use anyhow::Result;
use serde::Deserialize;
use telarterm_sys::ProcInfo;

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct AgentDef {
    pub id: String,
    pub name: String,
    /// Executable basenames that identify this agent.
    pub binaries: Vec<String>,
    #[serde(default = "default_color")]
    pub color: String,
    /// Hook integration available: "claude" | "codex" | "opencode".
    #[serde(default)]
    pub hook: Option<String>,
    /// Optional shell command template for resuming a session. `{session}` is
    /// replaced with a shell-quoted session id. Configure in agents.toml.
    #[serde(default)]
    pub resume: Option<String>,
    /// Screen text that means the agent is working.
    #[serde(default)]
    pub busy_patterns: Vec<String>,
    /// Screen text that means the agent is waiting for the user (permission, choice...).
    #[serde(default)]
    pub waiting_patterns: Vec<String>,
    /// Composer completions for the agent's CLI (beyond what Carapace knows).
    #[serde(default)]
    pub completions: AgentCompletions,
    /// Badge text in the Home tab (e.g. "CC"); defaults to the name's initials.
    #[serde(default)]
    pub monogram: Option<String>,
    /// Shell command template that starts a chat from the Home tab.
    /// `{prompt}` is the first message (required); `{session}`, when present,
    /// is a session id Telar generates so it can resume the chat later.
    #[serde(default)]
    pub launch: Option<String>,
    /// Command that signs in, offered when no credentials are found.
    #[serde(default)]
    pub login: Option<String>,
    /// Credential files; any match means signed in.
    #[serde(default)]
    pub auth: Vec<crate::launch::AuthCheck>,
    /// Environment variables (API keys) that also mean signed in.
    #[serde(default)]
    pub auth_env: Vec<String>,
    /// Where to find a new session's id when no hook reports it:
    /// "codex" | "opencode" | "gemini".
    #[serde(default)]
    pub discover: Option<String>,
    /// Where the agent keeps past sessions, listed in the Home tab:
    /// "claude" | "codex" | "opencode".
    #[serde(default)]
    pub history: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct AgentCompletions {
    /// Subcommand → description.
    #[serde(default)]
    pub subcommands: std::collections::BTreeMap<String, String>,
    /// Flag → description.
    #[serde(default)]
    pub flags: std::collections::BTreeMap<String, String>,
    /// Flags whose value is a session id (e.g. `--resume`).
    #[serde(default)]
    pub session_flags: Vec<String>,
    /// Where sessions are listed from: `"claude"`.
    #[serde(default)]
    pub sessions: Option<String>,
}

fn default_color() -> String {
    "#a6adc8".into()
}

impl AgentDef {
    pub fn color_u32(&self) -> u32 {
        u32::from_str_radix(self.color.trim_start_matches('#'), 16).unwrap_or(0xa6adc8)
    }

    /// Build the configured resume command without interpreting the session id
    /// as shell syntax. A template without `{session}` is not actionable.
    pub fn resume_command(&self, session: &str) -> Option<String> {
        let template = self.resume.as_deref()?;
        if !template.contains("{session}") {
            return None;
        }
        Some(template.replace("{session}", &crate::launch::shell_quote(session)))
    }
}

#[derive(Deserialize)]
struct File {
    #[serde(default)]
    agent: Vec<AgentDef>,
}

#[derive(Clone, Debug, Default)]
pub struct Registry {
    pub agents: Vec<AgentDef>,
}

pub fn user_config_path() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_default()
        .join(".config")
        .join("telar")
        .join("agents.toml")
}

impl Registry {
    pub fn builtin() -> Self {
        Self::parse(include_str!("agents.toml")).expect("builtin agents.toml")
    }

    pub fn parse(src: &str) -> Result<Self> {
        let f: File = toml::from_str(src)?;
        Ok(Self { agents: f.agent })
    }

    /// Builtins merged with the user's file (same id replaces, new ids are appended).
    pub fn load() -> Self {
        let mut reg = Self::builtin();
        if let Ok(src) = std::fs::read_to_string(user_config_path()) {
            match Self::parse(&src) {
                Ok(user) => reg.merge(user),
                Err(e) => eprintln!("telar: invalid agents.toml: {e}"),
            }
        }
        reg
    }

    pub fn merge(&mut self, other: Registry) {
        for a in other.agents {
            if let Some(slot) = self.agents.iter_mut().find(|x| x.id == a.id) {
                *slot = a;
            } else {
                self.agents.push(a);
            }
        }
    }

    pub fn get(&self, id: &str) -> Option<&AgentDef> {
        self.agents.iter().find(|a| a.id == id)
    }

    pub fn match_process(&self, p: &ProcInfo) -> Option<&AgentDef> {
        let names = p.candidate_names();
        self.agents.iter().find(|a| {
            a.binaries
                .iter()
                .any(|b| names.iter().any(|n| n == &b.to_lowercase()))
        })
    }

    /// First agent found in the process list (ordered: foreground leader first).
    pub fn detect<'a>(&self, procs: &'a [ProcInfo]) -> Option<(&AgentDef, &'a ProcInfo)> {
        procs
            .iter()
            .find_map(|p| self.match_process(p).map(|a| (a, p)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(name: &str, args: &[&str]) -> ProcInfo {
        ProcInfo {
            pid: 1,
            ppid: 0,
            name: name.into(),
            args: args.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn detects_agents() {
        let r = Registry::builtin();
        assert_eq!(
            r.match_process(&proc("claude", &["claude"])).unwrap().id,
            "claude"
        );
        assert_eq!(
            r.match_process(&proc("node", &["node", "/x/bin/codex.js"]))
                .unwrap()
                .id,
            "codex"
        );
        assert_eq!(
            r.match_process(&proc("opencode", &["opencode"]))
                .unwrap()
                .id,
            "opencode"
        );
        assert!(r.match_process(&proc("vim", &["vim", "a.rs"])).is_none());
    }

    #[test]
    fn builtin_completion_specs() {
        let r = Registry::builtin();
        let claude = &r.get("claude").unwrap().completions;
        assert_eq!(claude.sessions.as_deref(), Some("claude"));
        assert!(claude.session_flags.contains(&"--resume".to_string()));
        let codex = &r.get("codex").unwrap().completions;
        assert!(codex.subcommands.contains_key("exec"));
        assert!(codex.flags.contains_key("--model"));
        assert!(r.get("gemini").unwrap().completions.flags.is_empty());
    }

    #[test]
    fn user_override() {
        let mut r = Registry::builtin();
        let n = r.agents.len();
        r.merge(Registry::parse("[[agent]]\nid='claude'\nname='C'\nbinaries=['claude','cc']\n[[agent]]\nid='mine'\nname='Mine'\nbinaries=['mine']").unwrap());
        assert_eq!(r.agents.len(), n + 1);
        assert_eq!(r.get("claude").unwrap().binaries, vec!["claude", "cc"]);
    }

    #[test]
    fn resume_command_quotes_session_ids_and_requires_placeholder() {
        let agent = Registry::parse("[[agent]]\nid='custom'\nname='Custom'\nbinaries=['custom']\nresume='custom --load {session}'").unwrap();
        assert_eq!(
            agent
                .get("custom")
                .unwrap()
                .resume_command("id'$(touch nope)"),
            Some("custom --load 'id'\\''$(touch nope)'".into())
        );
        let no_placeholder = Registry::parse(
            "[[agent]]\nid='custom'\nname='Custom'\nbinaries=['custom']\nresume='custom --resume'",
        )
        .unwrap();
        assert_eq!(
            no_placeholder.get("custom").unwrap().resume_command("id"),
            None
        );
    }
}
