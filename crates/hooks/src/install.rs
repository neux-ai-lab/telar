//! Install Telar hooks into each agent's config. Always called after the user confirms.
//! Existing hooks are preserved; a `.telar-backup` copy is written before any change.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

pub const CLAUDE_EVENTS: &[&str] = &[
    "SessionStart",
    "InstructionsLoaded",
    "UserPromptSubmit",
    "PreToolUse",
    "PostToolUse",
    "Notification",
    "PermissionRequest",
    "Stop",
    "StopFailure",
    "SubagentStart",
    "SubagentStop",
    "SessionEnd",
];

const MARKER: &str = "telar-hook";

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Installed,
    AlreadyInstalled,
}

pub fn claude_settings_path() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_default()
        .join(".claude")
        .join("settings.json")
}
pub fn codex_config_path() -> PathBuf {
    std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(".codex"))
        .join("config.toml")
}
pub fn opencode_plugin_path() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_default()
        .join(".config")
        .join("opencode")
        .join("plugins")
        .join("telar.js")
}

fn backup(path: &Path) -> Result<()> {
    if path.exists() {
        let mut b = path.as_os_str().to_owned();
        b.push(".telar-backup");
        std::fs::copy(path, PathBuf::from(b))?;
    }
    Ok(())
}

fn quote(p: &Path) -> String {
    format!("'{}'", p.to_string_lossy().replace('\'', "'\\''"))
}

pub fn claude_installed(settings: &Path) -> bool {
    std::fs::read_to_string(settings).is_ok_and(|s| s.contains(MARKER))
}

pub fn install_claude(settings: &Path, hook_bin: &Path) -> Result<Outcome> {
    let mut root = parse_json(&read_optional(settings)?)?;
    if !merge_json_hooks(&mut root, CLAUDE_EVENTS, hook_bin, "claude")? {
        return Ok(Outcome::AlreadyInstalled);
    }
    write_config(settings, &(serde_json::to_string_pretty(&root)? + "\n"))?;
    Ok(Outcome::Installed)
}

pub fn codex_installed(config: &Path) -> bool {
    std::fs::read_to_string(config).is_ok_and(|s| s.contains(MARKER))
}

pub fn install_codex(config: &Path, hook_bin: &Path) -> Result<Outcome> {
    let src = match std::fs::read_to_string(config) {
        Ok(src) => src,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(err).context("could not read config.toml"),
    };
    let mut doc: toml_edit::DocumentMut = src.parse().context("invalid config.toml")?;
    if let Some(existing) = doc.get("notify") {
        if existing.to_string().contains(MARKER) {
            return Ok(Outcome::AlreadyInstalled);
        }
        bail!(
            "Codex already has `notify = {}`; refusing to overwrite it",
            existing.to_string().trim()
        );
    }
    let mut arr = toml_edit::Array::new();
    arr.push(hook_bin.to_string_lossy().to_string());
    arr.push("codex");
    // `notify` must be a top-level key, so insert it before any table.
    doc.insert("notify", toml_edit::value(arr));
    doc.sort_values_by(|a, _, b, _| (a.get() != "notify").cmp(&(b.get() != "notify")));
    backup(config)?;
    if let Some(dir) = config.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(config, doc.to_string())?;
    Ok(Outcome::Installed)
}

pub fn opencode_installed(plugin: &Path) -> bool {
    std::fs::read_to_string(plugin).is_ok_and(|source| source == OPENCODE_PLUGIN)
}

const OPENCODE_HEADER: &str = "// Telar — reports opencode session state";

pub const OPENCODE_PLUGIN: &str = r#"// Telar — reports opencode session state to the Telar terminal.
// Does nothing outside Telar (TELAR_SOCK / TELAR_TERM_ID unset).
import net from "node:net"

export const TelarPlugin = async ({ directory }) => {
  const sock = process.env.TELAR_SOCK
  const term = Number(process.env.TELAR_TERM_ID)
  const token = process.env.TELAR_HOOK_TOKEN
  let active
  let cost = 0
  let sessionTokens = 0
  const seen = new Set()
  const skills = new Map()
  const send = (type, session_id, tool_name, metadata = {}) => {
    if (session_id && active && session_id !== active) return
    if (session_id && !active) active = session_id
    if (!sock || !term || !token) return
    try {
      const c = net.createConnection(sock, () => {
        c.end(JSON.stringify({ term_id: term, token, source: "opencode", event: { type, session_id, cwd: directory, tool_name, ...metadata } }) + "\n")
      })
      c.setTimeout(300, () => c.destroy())
      c.on("error", () => {})
    } catch {}
  }
  return {
    "tool.execute.before": async ({ tool, sessionID, callID }, output) => {
      const args = output?.args ?? {}
      // The task tool runs a subagent in a child session.
      const subagent = tool === "task" && typeof callID === "string"
        ? { key: callID.slice(0, 256), description: String(args.description ?? "subagent").slice(0, 200), subagent_type: typeof args.subagent_type === "string" ? args.subagent_type.slice(0, 128) : undefined }
        : undefined
      send("tool.execute.before", sessionID, tool, { subagent })
      if (tool === "skill" && sessionID === active && typeof args.name === "string" && skills.size < 64) {
        skills.set(callID, args.name.slice(0, 128))
      }
    },
    "tool.execute.after": async ({ tool, sessionID, callID }) => {
      const skill = skills.get(callID)
      skills.delete(callID)
      const subagent_done = tool === "task" && typeof callID === "string" ? callID.slice(0, 256) : undefined
      send("tool.execute.after", sessionID, tool, { skill, subagent_done })
    },
    event: async ({ event }) => {
      switch (event.type) {
        case "session.created": {
          const info = event.properties?.info
          if (info?.id && !info.parentID) {
            active = info.id
            skills.clear()
            seen.clear()
            cost = 0
            sessionTokens = 0
            send("session.started", active)
          }
          break
        }
        case "session.deleted":
          if (event.properties?.info?.id && event.properties.info.id === active) {
            send("session.ended", active)
            active = undefined
          }
          break
        case "message.part.updated": {
          const part = event.properties?.part
          if (part?.type !== "step-finish" || !active || part.sessionID !== active) break
          const t = part.tokens
          if (!t || typeof part.id !== "string") break
          const sum = [t.input, t.output, t.reasoning, t.cache?.read, t.cache?.write]
            .filter(Number.isSafeInteger).reduce((a, b) => a + b, 0)
          const tokens = Number.isSafeInteger(t.total) ? t.total : sum
          if (seen.has(part.id) || seen.size > 4096) break
          seen.add(part.id)
          if (Number.isFinite(part.cost) && part.cost >= 0) cost += part.cost
          if (tokens > 0) {
            sessionTokens += tokens
            send("usage.step", active, undefined, {
              token_samples: [{ id: part.id, tokens }],
              context_tokens: [t.input, t.cache?.read, t.cache?.write].filter(Number.isSafeInteger).reduce((a, b) => a + b, 0),
              output_tokens: t.output,
              cached_input_tokens: t.cache?.read,
              session_tokens: sessionTokens,
              cost_usd: cost > 0 ? cost : undefined,
            })
          }
          break
        }
        case "message.updated": {
          const info = event.properties?.info
          if (info?.role === "assistant" && info.time?.completed && active && info.sessionID === active) {
            send("usage.step", active, undefined, { model: info.modelID })
          }
          break
        }
        case "session.idle":
        case "session.error":
        case "permission.updated":
        case "permission.asked":
          send(event.type, event.properties?.sessionID)
          break
        case "session.status":
          send(event.properties?.status?.type === "busy" ? "session.busy" : "session.idle", event.properties?.sessionID)
          break
      }
    },
  }
}
"#;

/// Rewrites an older copy of Telar's own OpenCode plugin with the current one.
/// Unrelated plugins and missing files are left alone. Returns true if updated.
pub fn refresh_opencode(plugin: &Path) -> Result<bool> {
    let Ok(source) = std::fs::read_to_string(plugin) else {
        return Ok(false);
    };
    if source == OPENCODE_PLUGIN || !source.starts_with(OPENCODE_HEADER) {
        return Ok(false);
    }
    install_opencode(plugin).map(|_| true)
}

pub fn install_opencode(plugin: &Path) -> Result<Outcome> {
    if plugin.exists() {
        let source = std::fs::read_to_string(plugin)?;
        if source == OPENCODE_PLUGIN {
            return Ok(Outcome::AlreadyInstalled);
        }
        anyhow::ensure!(
            source.starts_with(OPENCODE_HEADER),
            "refusing to replace an unrelated plugin"
        );
        backup(plugin)?;
    }
    if let Some(dir) = plugin.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(plugin, OPENCODE_PLUGIN)?;
    Ok(Outcome::Installed)
}

const CODEX_EVENTS: &[&str] = &[
    "SessionStart",
    "UserPromptSubmit",
    "PreToolUse",
    "PostToolUse",
    "PermissionRequest",
    "Stop",
    "SessionEnd",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Agent {
    Claude,
    Codex,
    OpenCode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    NotInstalled,
    Installed,
    UpdateAvailable,
}

impl Agent {
    pub const ALL: [Self; 3] = [Self::Claude, Self::Codex, Self::OpenCode];

    pub fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Codex => "Codex",
            Self::OpenCode => "OpenCode",
        }
    }

    pub fn path(self) -> PathBuf {
        match self {
            Self::Claude => claude_settings_path(),
            Self::Codex => codex_activity_path(&codex_config_path()),
            Self::OpenCode => opencode_plugin_path(),
        }
    }

    pub fn status(self, hook: &Path) -> Status {
        self.status_at(&self.path(), hook)
    }

    fn status_at(self, path: &Path, hook: &Path) -> Status {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Status::NotInstalled;
        };
        let installed = match self {
            Self::Claude => serde_json::from_str::<Value>(&text).is_ok_and(|json| {
                CLAUDE_EVENTS
                    .iter()
                    .all(|event| json_registered(&json, event, &command(hook, "claude")))
            }),
            Self::Codex if path.extension().is_some_and(|ext| ext == "toml") => {
                text.parse::<toml_edit::DocumentMut>().is_ok_and(|doc| {
                    CODEX_EVENTS
                        .iter()
                        .all(|event| toml_registered(&doc, event, &command(hook, "codex")))
                })
            }
            Self::Codex => serde_json::from_str::<Value>(&text).is_ok_and(|json| {
                CODEX_EVENTS
                    .iter()
                    .all(|event| json_registered(&json, event, &command(hook, "codex")))
            }),
            Self::OpenCode => text == OPENCODE_PLUGIN,
        };
        if installed {
            Status::Installed
        } else if text.contains(MARKER)
            || (self == Self::OpenCode && text.starts_with(OPENCODE_HEADER))
        {
            Status::UpdateAvailable
        } else {
            Status::NotInstalled
        }
    }

    pub fn install_at(self, path: &Path, hook: &Path) -> Result<Outcome> {
        match self {
            Self::Claude => install_claude(path, hook),
            Self::Codex => install_codex_activity(path, hook),
            Self::OpenCode => install_opencode(path),
        }
    }

    /// Remove only Telar-owned configuration, preserving user hooks.
    pub fn uninstall_at(self, path: &Path, hook: &Path) -> Result<bool> {
        match self {
            Self::OpenCode => {
                let Ok(source) = std::fs::read_to_string(path) else {
                    return Ok(false);
                };
                if !source.starts_with(OPENCODE_HEADER) {
                    return Ok(false);
                }
                backup(path)?;
                std::fs::remove_file(path)?;
                Ok(true)
            }
            Self::Claude => {
                let old = read_optional(path)?;
                if old.trim().is_empty() {
                    return Ok(false);
                }
                let mut root = parse_json(&old)?;
                let mut changed = remove_json_hooks(&mut root, CLAUDE_EVENTS);
                if let Some(line) = root.get("statusLine").and_then(|v| v["command"].as_str()) {
                    if let Some(wrapped) = parse_statusline(line) {
                        let object = root
                            .as_object_mut()
                            .context("settings.json is not an object")?;
                        if let Some(user) = wrapped {
                            object.insert(
                                "statusLine".into(),
                                json!({"type":"command","command":user}),
                            );
                        } else {
                            object.remove("statusLine");
                        }
                        changed = true;
                    }
                }
                if changed {
                    write_config(path, &(serde_json::to_string_pretty(&root)? + "\n"))?;
                }
                let _ = hook;
                Ok(changed)
            }
            Self::Codex if path.extension().is_some_and(|e| e == "toml") => {
                let old = read_optional(path)?;
                let mut doc: toml_edit::DocumentMut = old.parse().context("invalid config.toml")?;
                let mut changed = false;
                if let Some(hooks) = doc.get_mut("hooks").and_then(toml_edit::Item::as_table_mut) {
                    for event in CODEX_EVENTS {
                        if let Some(groups) = hooks
                            .get_mut(event)
                            .and_then(toml_edit::Item::as_array_of_tables_mut)
                        {
                            for group in groups.iter_mut() {
                                if let Some(entries) = group
                                    .get_mut("hooks")
                                    .and_then(toml_edit::Item::as_array_of_tables_mut)
                                {
                                    let before = entries.len();
                                    entries.retain(|entry| {
                                        !entry
                                            .get("command")
                                            .and_then(toml_edit::Item::as_str)
                                            .is_some_and(|s| s.contains(MARKER))
                                    });
                                    changed |= before != entries.len();
                                }
                            }
                        }
                    }
                }
                if changed {
                    write_config(path, &doc.to_string())?;
                }
                let _ = hook;
                Ok(changed)
            }
            Self::Codex => {
                let old = read_optional(path)?;
                if old.trim().is_empty() {
                    return Ok(false);
                }
                let mut root = parse_json(&old)?;
                let changed = remove_json_hooks(&mut root, CODEX_EVENTS);
                if changed {
                    write_config(path, &(serde_json::to_string_pretty(&root)? + "\n"))?;
                }
                let _ = hook;
                Ok(changed)
            }
        }
    }
}

fn remove_json_hooks(root: &mut Value, events: &[&str]) -> bool {
    let mut changed = false;
    let Some(hooks) = root.get_mut("hooks").and_then(Value::as_object_mut) else {
        return false;
    };
    for event in events {
        if let Some(groups) = hooks.get_mut(*event).and_then(Value::as_array_mut) {
            for group in groups.iter_mut() {
                if let Some(entries) = group["hooks"].as_array_mut() {
                    let before = entries.len();
                    entries.retain(|entry| {
                        !entry["command"]
                            .as_str()
                            .is_some_and(|s| s.contains(MARKER))
                    });
                    changed |= before != entries.len();
                }
            }
            groups.retain(|group| group["hooks"].as_array().is_none_or(|a| !a.is_empty()));
            if groups.is_empty() {
                hooks.remove(*event);
            }
        }
    }
    if hooks.is_empty() {
        root.as_object_mut().unwrap().remove("hooks");
    }
    changed
}

fn command(hook: &Path, source: &str) -> String {
    format!("{} {source}", quote(hook))
}

fn owned_command(value: &str, source: &str) -> bool {
    value.starts_with('\'') && value.ends_with(&format!("/telar-hook' {source}"))
}

fn json_registered(root: &Value, event: &str, command: &str) -> bool {
    root["hooks"][event].as_array().is_some_and(|groups| {
        groups.iter().any(|group| {
            group["hooks"].as_array().is_some_and(|hooks| {
                hooks
                    .iter()
                    .any(|hook| hook["command"].as_str() == Some(command))
            })
        })
    })
}

fn codex_activity_path(config: &Path) -> PathBuf {
    let json = config.with_file_name("hooks.json");
    // Continue using whichever user-level format is already configured.
    if !json.exists()
        && std::fs::read_to_string(config)
            .ok()
            .and_then(|text| text.parse::<toml_edit::DocumentMut>().ok())
            .is_some_and(|doc| doc.get("hooks").is_some())
    {
        config.to_path_buf()
    } else {
        json
    }
}

fn read_optional(path: &Path) -> Result<String> {
    match std::fs::read_to_string(path) {
        Ok(value) => Ok(value),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(error).with_context(|| format!("could not read {}", path.display())),
    }
}

fn write_config(path: &Path, data: &str) -> Result<()> {
    backup(path)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, data)?;
    Ok(())
}

fn toml_registered(doc: &toml_edit::DocumentMut, event: &str, command: &str) -> bool {
    doc.get("hooks")
        .and_then(|hooks| hooks.get(event))
        .and_then(toml_edit::Item::as_array_of_tables)
        .is_some_and(|groups| {
            groups.iter().any(|group| {
                group
                    .get("hooks")
                    .and_then(toml_edit::Item::as_array_of_tables)
                    .is_some_and(|hooks| {
                        hooks.iter().any(|hook| {
                            hook.get("command").and_then(toml_edit::Item::as_str) == Some(command)
                        })
                    })
            })
        })
}

fn merge_json_hooks(root: &mut Value, events: &[&str], hook: &Path, source: &str) -> Result<bool> {
    let command = command(hook, source);
    let hooks = root
        .as_object_mut()
        .context("configuration is not an object")?
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .context("hooks is not an object")?;
    let mut changed = false;
    for event in events {
        let groups = hooks
            .entry(*event)
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .with_context(|| format!("{event} is not a list of hook groups"))?;
        let mut found = false;
        for group in groups.iter_mut() {
            if let Some(entries) = group["hooks"].as_array_mut() {
                for entry in entries {
                    if let Some(existing) = entry["command"].as_str()
                        && (existing == command || owned_command(existing, source))
                    {
                        found = true;
                        if existing != command {
                            entry["command"] = json!(command);
                            changed = true;
                        }
                    }
                }
            }
        }
        if !found {
            let mut group =
                json!({ "hooks": [{ "type": "command", "command": command, "timeout": 5 }] });
            if matches!(*event, "PreToolUse" | "PostToolUse" | "PermissionRequest") {
                group["matcher"] = json!(if source == "claude" { "*" } else { ".*" });
            }
            groups.push(group);
            changed = true;
        }
    }
    Ok(changed)
}

fn install_codex_activity(path: &Path, hook: &Path) -> Result<Outcome> {
    let old = read_optional(path)?;
    let next = if path.extension().is_some_and(|ext| ext == "toml") {
        use toml_edit::{ArrayOfTables, Item, Table, value};
        let mut doc: toml_edit::DocumentMut = old.parse().context("invalid config.toml")?;
        let command = command(hook, "codex");
        let mut changed = false;
        for event in CODEX_EVENTS {
            let hooks = doc
                .entry("hooks")
                .or_insert(Item::Table(Table::new()))
                .as_table_mut()
                .context("hooks must be a TOML table")?;
            let groups = hooks
                .entry(event)
                .or_insert(Item::ArrayOfTables(ArrayOfTables::new()))
                .as_array_of_tables_mut()
                .with_context(|| format!("{event} is not an array of hook tables"))?;
            let mut found = false;
            for group in groups.iter_mut() {
                if let Some(entries) = group
                    .get_mut("hooks")
                    .and_then(Item::as_array_of_tables_mut)
                {
                    for entry in entries.iter_mut() {
                        if let Some(existing) = entry.get("command").and_then(Item::as_str)
                            && (existing == command || owned_command(existing, "codex"))
                        {
                            found = true;
                            if existing != command {
                                entry.insert("command", value(&command));
                                changed = true;
                            }
                        }
                    }
                }
            }
            if !found {
                let mut entry = Table::new();
                entry.insert("type", value("command"));
                entry.insert("command", value(&command));
                entry.insert("timeout", value(5));
                let mut entries = ArrayOfTables::new();
                entries.push(entry);
                let mut group = Table::new();
                if matches!(*event, "PreToolUse" | "PostToolUse" | "PermissionRequest") {
                    group.insert("matcher", value(".*"));
                }
                group.insert("hooks", Item::ArrayOfTables(entries));
                groups.push(group);
                changed = true;
            }
        }
        if !changed {
            return Ok(Outcome::AlreadyInstalled);
        }
        doc.to_string()
    } else {
        let mut doc = parse_json(&old)?;
        if !merge_json_hooks(&mut doc, CODEX_EVENTS, hook, "codex")? {
            return Ok(Outcome::AlreadyInstalled);
        }
        serde_json::to_string_pretty(&doc)? + "\n"
    };
    write_config(path, &next)?;
    Ok(Outcome::Installed)
}

fn parse_json(input: &str) -> Result<Value> {
    if input.trim().is_empty() {
        Ok(json!({}))
    } else {
        serde_json::from_str(input).context("invalid JSON configuration")
    }
}

/// Flag after which a wrapped user status line command follows.
pub const STATUSLINE_THEN: &str = "--then";

/// Splits a Telar status line command into (hook binary part, wrapped user
/// command). Returns None for commands Telar does not own.
fn parse_statusline(value: &str) -> Option<Option<String>> {
    let prefix_end =
        value.find("/telar-hook' claude-statusline")? + "/telar-hook' claude-statusline".len();
    if !value.starts_with('\'') {
        return None;
    }
    let rest = value[prefix_end..].trim_start();
    if rest.is_empty() {
        return Some(None);
    }
    let quoted = rest.strip_prefix(STATUSLINE_THEN)?.trim_start();
    Some(Some(unquote(quoted)?))
}

/// Inverse of [`quote`] for one single-quoted shell word.
fn unquote(word: &str) -> Option<String> {
    let inner = word.strip_prefix('\'')?.strip_suffix('\'')?;
    let text = inner.replace("'\\''", "'");
    // Any other bare quote means this was not produced by `quote`.
    (!text.is_empty() && quote(Path::new(&text)) == word).then_some(text)
}

/// The status line command Telar installs; a user's own command keeps
/// running after Telar reads the data.
fn statusline_command(hook: &Path, wrapped: Option<&str>) -> String {
    match wrapped {
        None => command(hook, "claude-statusline"),
        Some(user) => format!(
            "{} {STATUSLINE_THEN} {}",
            command(hook, "claude-statusline"),
            quote(Path::new(user))
        ),
    }
}

pub fn claude_usage_status(path: &Path, hook: &Path) -> Option<Status> {
    let root = parse_json(&read_optional(path).ok()?).ok()?;
    match root.get("statusLine") {
        None => Some(Status::NotInstalled),
        Some(line) if line["type"] == "command" => {
            let existing = line["command"].as_str()?;
            match parse_statusline(existing) {
                Some(wrapped) if existing == statusline_command(hook, wrapped.as_deref()) => {
                    Some(Status::Installed)
                }
                Some(_) => Some(Status::UpdateAvailable),
                // A custom status line is wrapped, not replaced.
                None => Some(Status::NotInstalled),
            }
        }
        Some(_) => None,
    }
}

pub fn install_claude_usage(path: &Path, hook: &Path) -> Result<Outcome> {
    let mut root = parse_json(&read_optional(path)?)?;
    let root = root
        .as_object_mut()
        .context("settings.json is not an object")?;
    if let Some(line) = root.get_mut("statusLine") {
        anyhow::ensure!(
            line["type"] == "command",
            "existing Claude status line was left unchanged"
        );
        let existing = line["command"].as_str().unwrap_or_default().to_owned();
        let wrapped = match parse_statusline(&existing) {
            Some(wrapped) => wrapped,
            None if existing.trim().is_empty() => None,
            None => Some(existing.clone()),
        };
        let command = statusline_command(hook, wrapped.as_deref());
        if existing == command {
            return Ok(Outcome::AlreadyInstalled);
        }
        backup(path)?;
        line["command"] = json!(command);
    } else {
        root.insert(
            "statusLine".into(),
            json!({ "type": "command", "command": statusline_command(hook, None) }),
        );
    }
    write_config(path, &(serde_json::to_string_pretty(root)? + "\n"))?;
    Ok(Outcome::Installed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refresh_opencode_upgrades_only_our_plugin() {
        let dir = tempfile::tempdir().unwrap();
        let ours = dir.path().join("telar.js");
        std::fs::write(&ours, format!("{OPENCODE_HEADER} old\n")).unwrap();
        assert!(refresh_opencode(&ours).unwrap());
        assert_eq!(std::fs::read_to_string(&ours).unwrap(), OPENCODE_PLUGIN);
        assert!(!refresh_opencode(&ours).unwrap());
        let other = dir.path().join("other.js");
        std::fs::write(&other, "export const X = 1\n").unwrap();
        assert!(!refresh_opencode(&other).unwrap());
        assert!(!refresh_opencode(&dir.path().join("missing.js")).unwrap());
    }

    #[test]
    fn shell_quoting_preserves_literal_paths() {
        let path = Path::new("/tmp/it's $(echo unsafe) `echo bad` \"telar-hook\"");
        let output = std::process::Command::new("/bin/sh")
            .args(["-c", &format!("printf '%s' {}", quote(path))])
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            path.to_str().unwrap()
        );
    }

    #[test]
    fn unreadable_config_is_not_treated_as_empty() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config");
        // Invalid UTF-8 is an I/O read error, not a missing file.
        std::fs::write(&path, [0xff]).unwrap();
        assert!(install_claude(&path, Path::new("/opt/telar-hook")).is_err());
        assert!(install_codex(&path, Path::new("/opt/telar-hook")).is_err());
        assert_eq!(std::fs::read(path).unwrap(), [0xff]);
    }

    #[test]
    fn claude_preserves_existing_hooks() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        std::fs::write(&p, r#"{"model":"opus","hooks":{"Stop":[{"hooks":[{"type":"command","command":"other.sh"}]}]}}"#).unwrap();
        assert_eq!(
            install_claude(&p, Path::new("/opt/telar-hook")).unwrap(),
            Outcome::Installed
        );
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(v["model"], "opus");
        assert_eq!(v["hooks"]["Stop"].as_array().unwrap().len(), 2);
        assert_eq!(v["hooks"]["PreToolUse"][0]["matcher"], "*");
        assert!(dir.path().join("settings.json.telar-backup").exists());
        assert_eq!(
            install_claude(&p, Path::new("/opt/telar-hook")).unwrap(),
            Outcome::AlreadyInstalled
        );
    }

    #[test]
    fn uninstall_claude_removes_only_telar_hook_entries() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let hook = Path::new("/opt/telar-hook");
        install_claude(&path, hook).unwrap();
        let mut root: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        root["hooks"]["Stop"]
            .as_array_mut()
            .unwrap()
            .push(json!({"hooks":[{"type":"command","command":"custom.sh"}]}));
        std::fs::write(&path, serde_json::to_vec_pretty(&root).unwrap()).unwrap();
        assert!(Agent::Claude.uninstall_at(&path, hook).unwrap());
        let after: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert!(
            after["hooks"]["Stop"]
                .as_array()
                .unwrap()
                .iter()
                .any(|group| group["hooks"][0]["command"] == "custom.sh")
        );
        assert!(path.with_extension("json.telar-backup").exists());
    }

    #[test]
    fn uninstall_opencode_never_deletes_an_unowned_plugin() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("plugin.js");
        std::fs::write(&path, "export const Other = 1").unwrap();
        assert!(
            !Agent::OpenCode
                .uninstall_at(&path, Path::new("/unused"))
                .unwrap()
        );
        assert_eq!(
            std::fs::read_to_string(path).unwrap(),
            "export const Other = 1"
        );
    }

    #[test]
    fn codex_notify_top_level_and_conflict() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("config.toml");
        std::fs::write(
            &p,
            "model = \"gpt-5\"\n\n[mcp_servers.x]\ncommand = \"x\"\n",
        )
        .unwrap();
        install_codex(&p, Path::new("/opt/telar-hook")).unwrap();
        let s = std::fs::read_to_string(&p).unwrap();
        let doc: toml_edit::DocumentMut = s.parse().unwrap();
        assert!(doc["notify"].to_string().contains("telar-hook"));
        assert!(s.find("notify").unwrap() < s.find("[mcp_servers").unwrap());
        assert_eq!(
            install_codex(&p, Path::new("/opt/telar-hook")).unwrap(),
            Outcome::AlreadyInstalled
        );

        std::fs::write(&p, "notify = [\"other\"]\n").unwrap();
        assert!(install_codex(&p, Path::new("/opt/telar-hook")).is_err());
    }

    #[test]
    fn installing_one_agent_does_not_touch_other_configs() {
        let dir = tempfile::tempdir().unwrap();
        let claude = dir.path().join("settings.json");
        let config = dir.path().join("config.toml");
        let codex = dir.path().join("hooks.json");
        let plugin = dir.path().join("telar.js");
        let hook = Path::new("/bin/telar-hook");
        std::fs::write(&claude, "{}").unwrap();
        std::fs::write(&config, "notify = [\"user-notify\"]\n").unwrap();
        std::fs::write(&plugin, "// unrelated").unwrap();
        assert_eq!(
            Agent::Codex.install_at(&codex, hook).unwrap(),
            Outcome::Installed
        );
        assert_eq!(
            Agent::Codex.install_at(&codex, hook).unwrap(),
            Outcome::AlreadyInstalled
        );
        assert_eq!(Agent::Codex.status_at(&codex, hook), Status::Installed);
        assert_eq!(std::fs::read_to_string(claude).unwrap(), "{}");
        assert_eq!(
            std::fs::read_to_string(config).unwrap(),
            "notify = [\"user-notify\"]\n"
        );
        assert_eq!(std::fs::read_to_string(plugin).unwrap(), "// unrelated");
    }

    #[test]
    fn updates_inline_codex_hooks_without_replacing_user_hooks_or_notify() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let hook = Path::new("/new/telar-hook");
        let old = "notify = [\"custom\"]\n[[hooks.PreToolUse]]\n[[hooks.PreToolUse.hooks]]\ncommand = \"other-service\"\n";
        std::fs::write(&path, old).unwrap();
        assert_eq!(codex_activity_path(&path), path);
        assert_eq!(
            Agent::Codex.install_at(&path, hook).unwrap(),
            Outcome::Installed
        );
        assert_eq!(
            Agent::Codex.install_at(&path, hook).unwrap(),
            Outcome::AlreadyInstalled
        );
        let config = std::fs::read_to_string(&path).unwrap();
        assert!(config.contains("notify = [\"custom\"]"));
        assert!(config.contains("other-service"));
        assert_eq!(Agent::Codex.status_at(&path, hook), Status::Installed);
        assert_eq!(
            std::fs::read_to_string(dir.path().join("config.toml.telar-backup")).unwrap(),
            old
        );
    }

    #[test]
    fn claude_usage_is_opt_in_and_leaves_custom_status_line_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let hook = Path::new("/bin/telar-hook");
        Agent::Claude.install_at(&path, hook).unwrap();
        assert_eq!(claude_usage_status(&path, hook), Some(Status::NotInstalled));
        assert_eq!(
            install_claude_usage(&path, hook).unwrap(),
            Outcome::Installed
        );
        assert_eq!(claude_usage_status(&path, hook), Some(Status::Installed));
        assert_eq!(
            install_claude_usage(&path, hook).unwrap(),
            Outcome::AlreadyInstalled
        );
        // A custom status line is wrapped: Telar reads the data, the user's
        // command still draws the bar.
        let custom = r#"{"statusLine":{"type":"command","command":"bash ~/it's.sh"}}"#;
        std::fs::write(&path, custom).unwrap();
        assert_eq!(claude_usage_status(&path, hook), Some(Status::NotInstalled));
        assert_eq!(
            install_claude_usage(&path, hook).unwrap(),
            Outcome::Installed
        );
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let installed = saved["statusLine"]["command"].as_str().unwrap();
        assert_eq!(
            parse_statusline(installed),
            Some(Some("bash ~/it's.sh".into()))
        );
        assert_eq!(claude_usage_status(&path, hook), Some(Status::Installed));
        assert_eq!(
            install_claude_usage(&path, hook).unwrap(),
            Outcome::AlreadyInstalled
        );
        // A moved binary keeps the wrapped command.
        let moved = Path::new("/new/place/telar-hook");
        assert_eq!(
            claude_usage_status(&path, moved),
            Some(Status::UpdateAvailable)
        );
        install_claude_usage(&path, moved).unwrap();
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            parse_statusline(saved["statusLine"]["command"].as_str().unwrap()),
            Some(Some("bash ~/it's.sh".into()))
        );
        // The shell sees the wrapped command as one argument.
        let out = std::process::Command::new("/bin/sh")
            .args([
                "-c",
                &format!("printf '%s|' {}", quote(Path::new("bash ~/it's.sh"))),
            ])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8(out.stdout).unwrap(), "bash ~/it's.sh|");
    }
}
