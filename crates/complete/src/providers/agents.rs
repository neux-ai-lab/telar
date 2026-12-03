//! Coding-agent CLIs: agent binaries in command position, their subcommands and
//! flags from the registry spec, and resumable sessions (dynamic, async).
use crate::parse::TokenKind;
use crate::provider::*;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

const MAX_SESSIONS: usize = 30;
/// Session files can be large: only their head is read for a description.
const SESSION_HEAD_BYTES: u64 = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionSource {
    /// `~/.claude/projects/<cwd-slug>/<session-id>.jsonl`.
    Claude,
}

impl SessionSource {
    pub fn parse(name: &str) -> Option<Self> {
        (name == "claude").then_some(Self::Claude)
    }
}

#[derive(Clone, Debug, Default)]
pub struct AgentSpec {
    pub name: String,
    pub binaries: Vec<String>,
    pub subcommands: BTreeMap<String, String>,
    pub flags: BTreeMap<String, String>,
    /// Flags whose value is a session id.
    pub session_flags: Vec<String>,
    pub sessions: Option<SessionSource>,
}

/// (PATH the lookup ran against, agent binaries found on it).
type Installed = (Arc<[PathBuf]>, Arc<Vec<String>>);

pub struct Agents {
    specs: Vec<AgentSpec>,
    /// Agent binaries found on the last PATH seen (only installed agents are offered).
    installed: Mutex<Option<Installed>>,
}

impl Agents {
    pub fn new(specs: Vec<AgentSpec>) -> Self {
        Self {
            specs,
            installed: Mutex::new(None),
        }
    }

    fn installed(&self, req: &Request) -> Arc<Vec<String>> {
        let mut cache = self.installed.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((path, found)) = cache.as_ref()
            && *path == req.ctx.path
        {
            return found.clone();
        }
        let path_var = req.ctx.path_var();
        let found: Arc<Vec<String>> = Arc::new(
            self.specs
                .iter()
                .flat_map(|s| s.binaries.iter())
                .filter(|b| which::which_in(b, Some(&path_var), &req.ctx.cwd).is_ok())
                .cloned()
                .collect(),
        );
        *cache = Some((req.ctx.path.clone(), found.clone()));
        found
    }

    fn spec(&self, req: &Request) -> Option<&AgentSpec> {
        let command = req.command()?;
        let command = command.rsplit('/').next().unwrap_or(command);
        self.specs
            .iter()
            .find(|s| s.binaries.iter().any(|b| b == command))
    }

    fn wants_session(&self, req: &Request) -> Option<(&AgentSpec, SessionSource)> {
        let spec = self.spec(req)?;
        let source = spec.sessions?;
        let previous = req.info.previous()?.value.as_str();
        spec.session_flags
            .iter()
            .any(|f| f == previous)
            .then_some((spec, source))
    }

    fn batch(&self, req: &Request, items: Vec<Candidate>) -> Option<Batch> {
        Some(Batch {
            source: "agents",
            needle: req.info.current.value.clone(),
            replace: req.token_range(),
            items,
            weight: super::weight::AGENT,
        })
    }
}

impl CompletionProvider for Agents {
    fn id(&self) -> &'static str {
        "agents"
    }
    fn latency(&self, req: &Request) -> Latency {
        if self.wants_session(req).is_some() {
            Latency::Async
        } else {
            Latency::Instant
        }
    }
    fn applies(&self, req: &Request) -> bool {
        match req.info.kind {
            TokenKind::Command => !self.specs.is_empty(),
            TokenKind::Argument | TokenKind::Flag => self.spec(req).is_some(),
            _ => false,
        }
    }
    fn complete(&self, req: &Request, cancel: &Cancellation) -> anyhow::Result<Option<Batch>> {
        if req.info.kind == TokenKind::Command {
            let installed = self.installed(req);
            let items = self
                .specs
                .iter()
                .flat_map(|s| {
                    s.binaries
                        .iter()
                        .filter(|b| installed.contains(b))
                        .map(|b| Candidate::new(b.clone(), Kind::Agent).describe(s.name.clone()))
                })
                .collect();
            return Ok(self.batch(req, items));
        }
        if let Some((_, source)) = self.wants_session(req) {
            let items = match source {
                SessionSource::Claude => {
                    claude_sessions(&req.ctx.cwd, req.ctx.home.as_deref(), cancel)
                }
            };
            return Ok(self.batch(req, items));
        }
        let Some(spec) = self.spec(req) else {
            return Ok(None);
        };
        let token = &req.info.current.value;
        let mut items = Vec::new();
        if token.starts_with('-') {
            items.extend(
                spec.flags
                    .iter()
                    .map(|(f, d)| Candidate::new(f.clone(), Kind::Flag).describe(d.clone())),
            );
        } else if req.args().iter().all(|a| a.starts_with('-')) {
            // No positional yet: the subcommand slot.
            items.extend(
                spec.subcommands
                    .iter()
                    .map(|(s, d)| Candidate::new(s.clone(), Kind::Subcommand).describe(d.clone())),
            );
        }
        Ok(self.batch(req, items))
    }
}

/// Claude Code stores sessions per project directory, with every non-alphanumeric
/// character of the absolute path replaced by `-`.
pub fn claude_project_dir(home: &Path, cwd: &Path) -> PathBuf {
    let slug: String = cwd
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    home.join(".claude").join("projects").join(slug)
}

fn claude_sessions(cwd: &Path, home: Option<&Path>, cancel: &Cancellation) -> Vec<Candidate> {
    let Some(home) = home else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(claude_project_dir(home, cwd)) else {
        return Vec::new();
    };
    let mut files: Vec<(SystemTime, PathBuf)> = entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "jsonl"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    files.truncate(MAX_SESSIONS);
    let mut out = Vec::new();
    for (i, (modified, path)) in files.into_iter().enumerate() {
        if cancel.is_cancelled() {
            break;
        }
        let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let prompt = first_prompt(&path).unwrap_or_default();
        let age = format_age(modified);
        let mut c = Candidate::new(id, Kind::Argument).describe(if prompt.is_empty() {
            age
        } else {
            format!("{age} · {prompt}")
        });
        c.display = id.chars().take(8).collect::<String>() + "…";
        c.filter = Some(format!("{id} {prompt}"));
        // Newest first.
        c.boost = -(i as i32) * 5;
        out.push(c);
    }
    out
}

/// First user prompt of a Claude session (`{"type":"user","message":{"content":…}}`).
fn first_prompt(path: &Path) -> Option<String> {
    let file = std::fs::File::open(path).ok()?;
    let reader = BufReader::new(file.take(SESSION_HEAD_BYTES));
    for line in reader.lines().map_while(Result::ok) {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&line) else {
            continue;
        };
        if value.get("type").and_then(|t| t.as_str()) != Some("user") {
            continue;
        }
        let content = value.pointer("/message/content")?;
        let text = match content {
            serde_json::Value::String(s) => s.clone(),
            serde_json::Value::Array(parts) => parts
                .iter()
                .filter_map(|p| p.get("text").and_then(|t| t.as_str()))
                .collect::<Vec<_>>()
                .join(" "),
            _ => continue,
        };
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if text.is_empty() || text.starts_with('<') {
            continue;
        }
        return Some(text.chars().take(80).collect());
    }
    None
}

fn format_age(modified: SystemTime) -> String {
    let secs = modified.elapsed().map(|d| d.as_secs()).unwrap_or(0);
    match secs {
        0..60 => "just now".into(),
        60..3600 => format!("{}m ago", secs / 60),
        3600..86400 => format!("{}h ago", secs / 3600),
        _ => format!("{}d ago", secs / 86400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{context::ShellContext, parse::parse};
    use std::sync::Arc;

    fn request(line: &str, home: &Path, cwd: &Path) -> Request {
        Request {
            line: line.into(),
            cursor: line.len(),
            ctx: Arc::new(ShellContext {
                cwd: cwd.into(),
                home: Some(home.into()),
                path: vec![home.join("bin")].into(),
                ..Default::default()
            }),
            info: parse(line, line.len()),
            expanded: None,
            generation: 0,
        }
    }

    fn agents() -> Agents {
        Agents::new(vec![AgentSpec {
            name: "Claude Code".into(),
            binaries: vec!["claude".into()],
            subcommands: [("mcp".to_string(), "Configure MCP".to_string())].into(),
            flags: [("--model".to_string(), "Model".to_string())].into(),
            session_flags: vec!["--resume".into(), "-r".into()],
            sessions: Some(SessionSource::Claude),
        }])
    }

    #[test]
    fn slug_matches_claude_layout() {
        assert_eq!(
            claude_project_dir(Path::new("/h"), Path::new("/Users/kev/neux-ai/my.app")),
            PathBuf::from("/h/.claude/projects/-Users-kev-neux-ai-my-app")
        );
    }

    #[test]
    fn completes_binaries_flags_subcommands_and_sessions() {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().unwrap();
        let cwd = Path::new("/work/proj");
        std::fs::create_dir(home.path().join("bin")).unwrap();
        let bin = home.path().join("bin/claude");
        std::fs::write(&bin, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let dir = claude_project_dir(home.path(), cwd);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("abc123.jsonl"),
            "{\"type\":\"mode\"}\n{\"type\":\"user\",\"message\":{\"content\":\"fix the   build\"}}\n",
        )
        .unwrap();
        let none = Cancellation::default();
        let a = agents();
        let run = |line: &str| {
            let req = request(line, home.path(), cwd);
            assert!(a.applies(&req), "{line}");
            a.complete(&req, &none).unwrap().unwrap()
        };
        assert_eq!(run("cla").items[0].replacement, "claude");
        // Agents that are not installed are not offered.
        assert_eq!(run("cla").items.len(), 1);
        assert_eq!(run("claude --mo").items[0].replacement, "--model");
        assert_eq!(run("claude m").items[0].replacement, "mcp");
        let req = request("claude --resume ", home.path(), cwd);
        assert_eq!(a.latency(&req), Latency::Async);
        let sessions = run("claude --resume ");
        assert_eq!(sessions.items[0].replacement, "abc123");
        assert!(
            sessions.items[0]
                .description
                .as_deref()
                .unwrap()
                .ends_with("fix the build")
        );
    }
}
