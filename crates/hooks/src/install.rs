//! Install Telar hooks into each agent's config. Always called after the user confirms.
//! Existing hooks are preserved; a `.telar-backup` copy is written before any change.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

pub const CLAUDE_EVENTS: &[&str] = &[
    "SessionStart",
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
    dirs::home_dir()
        .unwrap_or_default()
        .join(".codex")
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
    let mut root: Value = match std::fs::read_to_string(settings) {
        Ok(s) if !s.trim().is_empty() => {
            serde_json::from_str(&s).context("invalid settings.json")?
        }
        Ok(_) => json!({}),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => json!({}),
        Err(err) => return Err(err).context("could not read settings.json"),
    };
    let command = format!("{} claude", quote(hook_bin));
    let hooks = root
        .as_object_mut()
        .context("settings.json is not an object")?
        .entry("hooks")
        .or_insert_with(|| json!({}));
    let hooks = hooks.as_object_mut().context("`hooks` is not an object")?;
    let mut changed = false;
    for event in CLAUDE_EVENTS {
        let list = hooks.entry(*event).or_insert_with(|| json!([]));
        let Some(arr) = list.as_array_mut() else {
            continue;
        };
        let present = arr.iter().any(|g| g.to_string().contains(MARKER));
        if !present {
            let mut group =
                json!({ "hooks": [{ "type": "command", "command": command, "timeout": 5 }] });
            if matches!(*event, "PreToolUse" | "PostToolUse" | "PermissionRequest") {
                group["matcher"] = json!("*");
            }
            arr.push(group);
            changed = true;
        }
    }
    if !changed {
        return Ok(Outcome::AlreadyInstalled);
    }
    backup(settings)?;
    if let Some(dir) = settings.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(settings, serde_json::to_string_pretty(&root)? + "\n")?;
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

pub const OPENCODE_PLUGIN: &str = r#"// Telar — reports opencode session state to the Telar terminal.
// Does nothing outside Telar (TELAR_SOCK / TELAR_TERM_ID unset).
import net from "node:net"

export const TelarPlugin = async () => {
  const sock = process.env.TELAR_SOCK
  const term = Number(process.env.TELAR_TERM_ID)
  const token = process.env.TELAR_HOOK_TOKEN
  const send = (type) => {
    if (!sock || !term || !token) return
    try {
      const c = net.createConnection(sock, () => {
        c.end(JSON.stringify({ term_id: term, token, source: "opencode", event: { type } }) + "\n")
      })
      c.setTimeout(300, () => c.destroy())
      c.on("error", () => {})
    } catch {}
  }
  return {
    event: async ({ event }) => {
      switch (event.type) {
        case "session.idle":
        case "session.error":
        case "permission.updated":
        case "permission.asked":
          send(event.type)
          break
        case "session.status":
          send(event.properties?.status?.type === "busy" ? "session.busy" : "session.idle")
          break
      }
    },
  }
}
"#;

pub fn install_opencode(plugin: &Path) -> Result<Outcome> {
    if plugin.exists() {
        let source = std::fs::read_to_string(plugin)?;
        if source == OPENCODE_PLUGIN {
            return Ok(Outcome::AlreadyInstalled);
        }
        anyhow::ensure!(
            source.starts_with("// Telar — reports opencode session state"),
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
