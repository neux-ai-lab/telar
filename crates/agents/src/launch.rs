//! Starting and resuming agent CLIs from the Home tab: whether an agent can
//! run here, the shell commands that start or resume it, and finding the
//! session id a CLI created when no hook reported it. No UI.
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::AgentDef;

/// Whether an agent can start a chat on this machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Availability {
    /// Installed and signed in (or needs no sign-in).
    Ready,
    /// Installed, but no credentials were found.
    SignIn,
    /// No executable on the shell's PATH or in the usual install folders.
    Install,
}

impl Availability {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ready => "Available",
            Self::SignIn => "Sign in",
            Self::Install => "Install",
        }
    }
}

/// Folders agents are usually installed in, beyond the shell's PATH.
pub fn usual_dirs(home: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"]
        .into_iter()
        .map(PathBuf::from)
        .collect();
    if let Some(home) = home {
        for dir in [
            ".local/bin",
            ".claude/local",
            ".bun/bin",
            ".npm-global/bin",
            ".opencode/bin",
            ".cargo/bin",
        ] {
            dirs.push(home.join(dir));
        }
    }
    dirs
}

/// First executable named one of `names` in `dirs`.
pub fn find_binary(names: &[String], dirs: &[PathBuf]) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    names.iter().find_map(|name| {
        dirs.iter().map(|dir| dir.join(name)).find(|path| {
            fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
    })
}

/// Where an agent stores its credentials: a file that exists and, when
/// `contains` is set, holds that text.
#[derive(Clone, Debug, Default, serde::Deserialize, PartialEq)]
pub struct AuthCheck {
    /// Path; a leading `~/` is the home folder.
    pub file: String,
    #[serde(default)]
    pub contains: Option<String>,
}

/// Read limit for credential files. `~/.claude.json` also holds per-project
/// state and grows to hundreds of KiB with the account near the end.
const AUTH_READ_LIMIT: u64 = 16 * 1024 * 1024;

fn expand(path: &str, home: &Path) -> PathBuf {
    match path.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None => PathBuf::from(path),
    }
}

impl AuthCheck {
    fn passes(&self, home: &Path) -> bool {
        let path = expand(&self.file, home);
        let Some(needle) = &self.contains else {
            return path.is_file();
        };
        let Ok(file) = fs::File::open(&path) else {
            return false;
        };
        let mut text = String::new();
        file.take(AUTH_READ_LIMIT)
            .read_to_string(&mut text)
            .is_ok_and(|_| text.contains(needle.as_str()))
    }
}

/// Installed (`binary`) and signed in? Agents that declare no credentials
/// are ready as soon as they are installed. `env` reads an environment
/// variable (API keys count as signed in).
pub fn availability(
    agent: &AgentDef,
    binary: Option<&Path>,
    home: &Path,
    env: impl Fn(&str) -> Option<String>,
) -> Availability {
    if binary.is_none() {
        return Availability::Install;
    }
    if agent.auth.is_empty() && agent.auth_env.is_empty() {
        return Availability::Ready;
    }
    let by_env = agent
        .auth_env
        .iter()
        .any(|name| env(name).is_some_and(|v| !v.trim().is_empty()));
    if by_env || agent.auth.iter().any(|check| check.passes(home)) {
        Availability::Ready
    } else {
        Availability::SignIn
    }
}

/// Single-quotes `text` for zsh, bash and fish.
pub fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// A prompt as one shell word: control characters (newlines included) become
/// spaces so the command stays on one line.
fn prompt_word(prompt: &str) -> String {
    let flat: String = prompt
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    shell_quote(flat.trim())
}

impl AgentDef {
    /// The Home tab can start this agent with a first message.
    pub fn can_launch(&self) -> bool {
        self.launch
            .as_deref()
            .is_some_and(|t| t.contains("{prompt}"))
    }

    /// The launch command chooses the session id (`{session}`), so Telar knows
    /// it before the agent starts.
    pub fn assigns_session(&self) -> bool {
        self.launch
            .as_deref()
            .is_some_and(|t| t.contains("{session}"))
    }

    /// The command that starts the agent with `prompt`. `session` fills
    /// `{session}` and is required when the template has it.
    pub fn launch_command(&self, prompt: &str, session: Option<&str>) -> Option<String> {
        let template = self.launch.as_deref().filter(|_| self.can_launch())?;
        let mut command = template.to_string();
        if command.contains("{session}") {
            command = command.replace("{session}", &shell_quote(session?));
        }
        // Last, so text in the prompt is never taken for a placeholder.
        Some(command.replace("{prompt}", &prompt_word(prompt)))
    }

    /// Short badge text: the configured monogram, else the name's initials.
    pub fn monogram(&self) -> String {
        if let Some(m) = self.monogram.as_deref().filter(|m| !m.trim().is_empty()) {
            return m.trim().chars().take(3).collect();
        }
        let initials: String = self
            .name
            .split_whitespace()
            .filter_map(|word| word.chars().next())
            .take(2)
            .collect::<String>()
            .to_uppercase();
        if initials.chars().count() >= 2 {
            initials
        } else {
            self.name.chars().take(2).collect::<String>().to_uppercase()
        }
    }
}

/// A random (version 4) UUID, for agents that accept a session id up front.
pub fn new_session_id() -> std::io::Result<String> {
    let mut bytes = [0u8; 16];
    fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    ))
}

// ---------- session discovery (agents without a hook report) ----------

/// Sessions created this long before the launch still count: file times and
/// the moment Telar records are not taken at the same instant.
const SLACK: Duration = Duration::from_secs(3);
/// Only the head of a session file is read to find its id.
const HEAD_LIMIT: u64 = 64 * 1024;
const OPENCODE_TIMEOUT: Duration = Duration::from_secs(10);

fn same_dir(a: &Path, b: &Path) -> bool {
    a == b
        || match (fs::canonicalize(a), fs::canonicalize(b)) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        }
}

/// When a file was created (its modification time where birth time is not kept).
fn born(meta: &fs::Metadata) -> Option<SystemTime> {
    meta.created().or_else(|_| meta.modified()).ok()
}

fn head(path: &Path) -> Option<String> {
    let mut text = String::new();
    fs::File::open(path)
        .ok()?
        .take(HEAD_LIMIT)
        .read_to_string(&mut text)
        .ok()?;
    Some(text)
}

/// Sessions an agent created in `cwd` after `since`, newest first, read from
/// where the agent `kind` (`codex`, `opencode`, `gemini`) keeps them. The
/// caller skips ids it already gave to another chat. Blocking: run it off
/// the UI thread.
pub fn discover_sessions(
    kind: &str,
    binary: Option<&Path>,
    cwd: &Path,
    since: SystemTime,
) -> Vec<String> {
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };
    let from_env = |name: &str, default: &str| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(default))
    };
    match kind {
        "codex" => codex_sessions(
            &from_env("CODEX_HOME", ".codex").join("sessions"),
            cwd,
            since,
        ),
        "gemini" => gemini_sessions(&home.join(".gemini").join("tmp"), cwd, since),
        "opencode" => {
            let db = crate::history::opencode_db(&home);
            if db.is_file() {
                opencode_db_sessions(&db, cwd, since)
            } else {
                binary
                    .map(|binary| opencode_sessions(binary, cwd, since))
                    .unwrap_or_default()
            }
        }
        _ => Vec::new(),
    }
}

/// Sessions created in `cwd` after `since`, from OpenCode's database.
fn opencode_db_sessions(db: &Path, cwd: &Path, since: SystemTime) -> Vec<String> {
    let since_ms = since
        .checked_sub(SLACK)
        .unwrap_or(UNIX_EPOCH)
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    crate::history::opencode_rows(db, 50)
        .into_iter()
        .filter(|(s, created)| *created >= since_ms && same_dir(&s.cwd, cwd))
        .map(|(s, _)| s.id)
        .collect()
}

/// Ids by creation time, newest first.
fn newest_first(mut found: Vec<(SystemTime, String)>) -> Vec<String> {
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    found.into_iter().map(|(_, id)| id).collect()
}

/// Day folders (`YYYY/MM/DD`) under `root`, newest first, at most `limit`.
pub(crate) fn newest_day_dirs(root: &Path, limit: usize) -> Vec<PathBuf> {
    fn sorted(dir: &Path) -> Vec<PathBuf> {
        let mut entries: Vec<PathBuf> = fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        entries.sort();
        entries.reverse();
        entries
    }
    let mut days = Vec::new();
    for year in sorted(root) {
        for month in sorted(&year) {
            for day in sorted(&month) {
                days.push(day);
                if days.len() == limit {
                    return days;
                }
            }
        }
    }
    days
}

/// Codex writes `sessions/YYYY/MM/DD/rollout-…-<id>.jsonl`; its first line is
/// the `session_meta` with the id and cwd.
fn codex_sessions(root: &Path, cwd: &Path, since: SystemTime) -> Vec<String> {
    let since = since.checked_sub(SLACK).unwrap_or(UNIX_EPOCH);
    let mut found = Vec::new();
    for day in newest_day_dirs(root, 2) {
        for entry in fs::read_dir(&day).into_iter().flatten().flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !name.starts_with("rollout-") || !name.ends_with(".jsonl") {
                continue;
            }
            let Some(created) = entry.metadata().ok().as_ref().and_then(born) else {
                continue;
            };
            if created < since {
                continue;
            }
            let Some(text) = head(&entry.path()) else {
                continue;
            };
            let Some(meta) = text
                .lines()
                .next()
                .and_then(|line| serde_json::from_str::<Value>(line).ok())
            else {
                continue;
            };
            let payload = &meta["payload"];
            let id = payload["id"].as_str().or(payload["session_id"].as_str());
            let in_cwd = payload["cwd"]
                .as_str()
                .is_some_and(|c| same_dir(Path::new(c), cwd));
            if meta["type"] == "session_meta"
                && in_cwd
                && let Some(id) = id
            {
                found.push((created, id.to_string()));
            }
        }
    }
    newest_first(found)
}

/// Gemini keeps `tmp/<project>/chats/session-*.json` with a `sessionId`. A
/// `.project_root` file, when the CLI writes one, must name `cwd`.
fn gemini_sessions(root: &Path, cwd: &Path, since: SystemTime) -> Vec<String> {
    let since = since.checked_sub(SLACK).unwrap_or(UNIX_EPOCH);
    let mut found = Vec::new();
    for project in fs::read_dir(root).into_iter().flatten().flatten() {
        let project = project.path();
        if let Ok(root) = fs::read_to_string(project.join(".project_root"))
            && !same_dir(Path::new(root.trim()), cwd)
        {
            continue;
        }
        for entry in fs::read_dir(project.join("chats"))
            .into_iter()
            .flatten()
            .flatten()
        {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !name.starts_with("session-") || !name.ends_with(".json") {
                continue;
            }
            let Some(created) = entry.metadata().ok().as_ref().and_then(born) else {
                continue;
            };
            if created < since {
                continue;
            }
            if let Some(id) = head(&entry.path()).and_then(|t| json_string_field(&t, "sessionId")) {
                found.push((created, id));
            }
        }
    }
    newest_first(found)
}

/// The value of the first `"field": "value"` in possibly truncated JSON.
fn json_string_field(text: &str, field: &str) -> Option<String> {
    let key = format!("\"{field}\"");
    let rest = &text[text.find(&key)? + key.len()..];
    let rest = rest.trim_start().strip_prefix(':')?.trim_start();
    let rest = rest.strip_prefix('"')?;
    let value = &rest[..rest.find('"')?];
    (!value.is_empty() && !value.contains('\\')).then(|| value.to_string())
}

fn opencode_sessions(binary: &Path, cwd: &Path, since: SystemTime) -> Vec<String> {
    let output = telarterm_sys::command::run(
        std::process::Command::new(binary)
            .args(["session", "list", "--format", "json", "-n", "20"])
            .current_dir(cwd),
        OPENCODE_TIMEOUT,
        &telarterm_sys::command::Cancellation::default(),
    );
    let Ok(output) = output.map_err(|err| eprintln!("telar: opencode session list: {err}")) else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let since_ms = since
        .checked_sub(SLACK)
        .unwrap_or(UNIX_EPOCH)
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    opencode_candidates(&String::from_utf8_lossy(&output.stdout), cwd, since_ms)
}

/// From `opencode session list --format json`: sessions in `cwd` created at
/// or after `since_ms`, newest first.
fn opencode_candidates(json: &str, cwd: &Path, since_ms: u64) -> Vec<String> {
    let Ok(Value::Array(list)) = serde_json::from_str::<Value>(json) else {
        return Vec::new();
    };
    let mut found: Vec<(u64, String)> = list
        .iter()
        .filter(|s| {
            s["directory"]
                .as_str()
                .is_some_and(|d| same_dir(Path::new(d), cwd))
        })
        .filter_map(|s| Some((s["created"].as_u64()?, s["id"].as_str()?)))
        .filter(|(created, _)| *created >= since_ms)
        .map(|(created, id)| (created, id.to_string()))
        .collect();
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    found.into_iter().map(|(_, id)| id).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Registry;

    fn agent(toml: &str) -> AgentDef {
        Registry::parse(&format!(
            "[[agent]]\nid='a'\nname='Some Agent'\nbinaries=['a']\n{toml}"
        ))
        .unwrap()
        .agents
        .remove(0)
    }

    #[test]
    fn launch_command_quotes_prompt_and_session() {
        let a = agent("launch='a --id {session} {prompt}'");
        assert!(a.can_launch() && a.assigns_session());
        assert_eq!(a.launch_command("hi", None), None);
        assert_eq!(
            a.launch_command("it's {session}\nnow", Some("u-1"))
                .unwrap(),
            "a --id 'u-1' 'it'\\''s {session} now'"
        );
        let plain = agent("launch='a {prompt}'");
        assert!(!plain.assigns_session());
        assert_eq!(plain.launch_command("x", None).unwrap(), "a 'x'");
        assert!(!agent("launch='a'").can_launch());
    }

    #[test]
    fn builtin_home_agents_launch_and_resume() {
        let registry = Registry::builtin();
        for id in ["claude", "codex", "opencode", "gemini"] {
            let a = registry.get(id).unwrap();
            assert!(a.can_launch(), "{id} launch");
            assert!(a.resume_command("s").is_some(), "{id} resume");
        }
        assert!(registry.get("claude").unwrap().assigns_session());
        assert_eq!(registry.get("codex").unwrap().monogram(), "CX");
        assert_eq!(agent("").monogram(), "SA");
    }

    #[test]
    fn session_ids_are_v4_uuids() {
        let id = new_session_id().unwrap();
        assert_eq!(id.len(), 36);
        assert_eq!(&id[14..15], "4");
        assert_ne!(id, new_session_id().unwrap());
    }

    #[test]
    fn availability_needs_binary_then_credentials() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let a = agent("auth_env=['A_KEY']\n[[agent.auth]]\nfile='~/.a.json'\ncontains='account'");
        let bin = Some(Path::new("/bin/a"));
        let none = |_: &str| None;
        assert_eq!(availability(&a, None, home, none), Availability::Install);
        assert_eq!(availability(&a, bin, home, none), Availability::SignIn);
        fs::write(home.join(".a.json"), "{}").unwrap();
        assert_eq!(availability(&a, bin, home, none), Availability::SignIn);
        fs::write(home.join(".a.json"), "{\"account\":1}").unwrap();
        assert_eq!(availability(&a, bin, home, none), Availability::Ready);
        fs::remove_file(home.join(".a.json")).unwrap();
        let key = |name: &str| (name == "A_KEY").then(|| "k".to_string());
        assert_eq!(availability(&a, bin, home, key), Availability::Ready);
        assert_eq!(
            availability(&agent(""), bin, home, none),
            Availability::Ready
        );
    }

    #[test]
    fn finds_codex_session_in_cwd_after_launch() {
        let temp = tempfile::tempdir().unwrap();
        let day = temp.path().join("2026/12/14");
        fs::create_dir_all(&day).unwrap();
        let cwd = temp.path().join("repo");
        fs::create_dir_all(&cwd).unwrap();
        let since = SystemTime::now();
        let meta = |id: &str, dir: &Path| {
            format!(
                "{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{id}\",\"cwd\":\"{}\"}}}}\n",
                dir.display()
            )
        };
        fs::write(
            day.join("rollout-x-other.jsonl"),
            meta("other", temp.path()),
        )
        .unwrap();
        assert!(codex_sessions(temp.path(), &cwd, since).is_empty());
        fs::write(day.join("rollout-x-mine.jsonl"), meta("mine", &cwd)).unwrap();
        assert_eq!(codex_sessions(temp.path(), &cwd, since), ["mine"]);
        let later = since + Duration::from_secs(60);
        assert!(codex_sessions(temp.path(), &cwd, later).is_empty());
    }

    #[test]
    fn finds_gemini_session_and_respects_project_root() {
        let temp = tempfile::tempdir().unwrap();
        let cwd = temp.path().join("repo");
        fs::create_dir_all(&cwd).unwrap();
        let chats = temp.path().join("tmp/abc/chats");
        fs::create_dir_all(&chats).unwrap();
        fs::write(
            chats.join("session-1.json"),
            "{\n  \"sessionId\": \"g-1\",\n  \"messages\": [",
        )
        .unwrap();
        let since = SystemTime::now();
        let root = temp.path().join("tmp");
        assert_eq!(gemini_sessions(&root, &cwd, since), ["g-1"]);
        fs::write(temp.path().join("tmp/abc/.project_root"), "/elsewhere").unwrap();
        assert!(gemini_sessions(&root, &cwd, since).is_empty());
    }

    #[test]
    fn picks_newest_opencode_session_in_cwd() {
        let temp = tempfile::tempdir().unwrap();
        let cwd = temp.path();
        let json = format!(
            r#"[{{"id":"old","created":10,"directory":"{d}"}},
                {{"id":"new","created":30,"directory":"{d}"}},
                {{"id":"elsewhere","created":40,"directory":"/x"}}]"#,
            d = cwd.display()
        );
        assert_eq!(opencode_candidates(&json, cwd, 20), ["new"]);
        assert_eq!(opencode_candidates(&json, cwd, 0), ["new", "old"]);
        assert!(opencode_candidates(&json, cwd, 50).is_empty());
        assert!(opencode_candidates("nope", cwd, 0).is_empty());
    }

    #[test]
    fn finds_only_executable_agent_binaries() {
        use std::os::unix::fs::PermissionsExt;
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let script = b.path().join("codex");
        std::fs::write(&script, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let plain = a.path().join("claude");
        std::fs::write(&plain, "not executable").unwrap();
        let dirs = vec![a.path().to_path_buf(), b.path().to_path_buf()];
        let names = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(find_binary(&names(&["claude"]), &dirs), None);
        assert_eq!(find_binary(&names(&["cc", "codex"]), &dirs), Some(script));
        // A folder named like the agent is not a program.
        std::fs::create_dir(a.path().join("opencode")).unwrap();
        assert_eq!(find_binary(&names(&["opencode"]), &dirs), None);
    }
}
