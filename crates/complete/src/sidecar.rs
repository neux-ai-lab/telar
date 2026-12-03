//! The managed Carapace sidecar: locating the pinned binary and running it.
//!
//! Telar never uses a globally installed `carapace`, so the version (and its JSON
//! export format) is the one pinned in `scripts/carapace.lock`.
use crate::provider::Cancellation;
use serde::Deserialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

pub const BINARY: &str = "carapace";
/// Cold starts (first exec after install, Gatekeeper) can take ~1 s; warm ~40 ms.
pub const TIMEOUT: Duration = Duration::from_millis(1500);
const LIST_TIMEOUT: Duration = Duration::from_secs(5);

/// `$TELAR_CARAPACE`, then next to the running executable (like `telar-hook`), then a
/// macOS bundle's `Contents/Resources/bin`.
pub fn locate() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("TELAR_CARAPACE") {
        let path = PathBuf::from(path);
        return is_executable(&path).then_some(path);
    }
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    [dir.join(BINARY), dir.join("../Resources/bin").join(BINARY)]
        .into_iter()
        .find(|p| is_executable(p))
}

fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[derive(Debug, Deserialize, Default)]
pub struct Export {
    #[serde(default)]
    pub nospace: String,
    #[serde(default)]
    pub values: Vec<Value>,
    #[serde(default)]
    pub messages: Vec<String>,
}

#[derive(Debug, Deserialize, Clone)]
pub struct Value {
    pub value: String,
    #[serde(default)]
    pub display: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub tag: String,
}

impl Export {
    /// Carapace's `nospace`: suffix characters after which no space is added (`*` = all).
    pub fn wants_space(&self, value: &str) -> bool {
        if self.nospace == "*" {
            return false;
        }
        !value
            .chars()
            .last()
            .is_some_and(|c| self.nospace.contains(c))
    }
}

pub struct Sidecar {
    bin: PathBuf,
    cache_dir: Option<PathBuf>,
}

/// What the sidecar sees of the session: never Telar's hook capability.
pub struct Env<'a> {
    pub cwd: &'a Path,
    pub path: String,
    pub home: Option<&'a Path>,
}

impl Sidecar {
    pub fn new(bin: PathBuf, cache_dir: Option<PathBuf>) -> Self {
        Self { bin, cache_dir }
    }

    pub fn bin(&self) -> &Path {
        &self.bin
    }

    fn command(&self, env: &Env) -> Command {
        let mut cmd = Command::new(&self.bin);
        cmd.current_dir(env.cwd).env_clear().env("PATH", &env.path);
        // Carapace prints nothing at all without HOME (it locates its config there).
        match env.home {
            Some(home) => {
                cmd.env("HOME", home);
            }
            None => {
                if let Some(home) = std::env::var_os("HOME") {
                    cmd.env("HOME", home);
                }
            }
        }
        for key in ["USER", "LANG", "LC_ALL", "TMPDIR", "XDG_CONFIG_HOME"] {
            if let Some(v) = std::env::var_os(key) {
                cmd.env(key, v);
            }
        }
        if let Some(dir) = &self.cache_dir {
            cmd.env("XDG_CACHE_HOME", dir);
        }
        cmd.env("CARAPACE_LENIENT", "1");
        cmd
    }

    /// Completers this Carapace build knows (`carapace --list`).
    pub fn list(&self, env: &Env, cancel: &Cancellation) -> anyhow::Result<HashSet<String>> {
        let mut cmd = self.command(env);
        cmd.arg("--list");
        let out = telarterm_sys::command::run(&mut cmd, LIST_TIMEOUT, cancel)?;
        let map: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(&out.stdout)?;
        Ok(map.into_iter().map(|(k, _)| k).collect())
    }

    /// `carapace <cmd> export <cmd> <args…> <current>`.
    pub fn export(
        &self,
        env: &Env,
        words: &[&str],
        current: &str,
        cancel: &Cancellation,
    ) -> anyhow::Result<Export> {
        let Some(command) = words.first() else {
            return Ok(Export::default());
        };
        let mut cmd = self.command(env);
        cmd.arg(command).arg("export").args(words).arg(current);
        let out = telarterm_sys::command::run(&mut cmd, TIMEOUT, cancel)?;
        if out.stdout.iter().all(u8::is_ascii_whitespace) {
            return Ok(Export::default());
        }
        Ok(serde_json::from_slice(&out.stdout)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn decodes_export_fixture() {
        let json = r#"{"version":"v1.18.2","messages":[],"noprefix":"","nospace":".","usage":"","values":[{"value":"--color","display":"--color","description":"Output colorization","style":"blue","tag":"longhand flags"},{"value":"checkout","display":"checkout","description":"Switch branches","style":"","tag":"main commands"}]}"#;
        let export: Export = serde_json::from_str(json).unwrap();
        assert_eq!(export.values.len(), 2);
        assert_eq!(export.values[1].tag, "main commands");
        assert!(export.wants_space("--color"));
        assert!(!export.wants_space("a."));
        let all = Export {
            nospace: "*".into(),
            ..Default::default()
        };
        assert!(!all.wants_space("x"));
    }

    #[test]
    fn runs_fake_sidecar_and_cancellation_kills_it() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("carapace");
        std::fs::write(
            &bin,
            "#!/bin/sh\nif [ \"$4\" = slow ]; then sleep 10; fi\nprintf '{\"nospace\":\"\",\"values\":[{\"value\":\"%s-done\"}]}' \"$5\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let sidecar = Sidecar::new(bin, None);
        let env = Env {
            cwd: dir.path(),
            path: "/usr/bin:/bin".into(),
            home: None,
        };
        let out = sidecar
            .export(&env, &["tool", "fast"], "x", &Cancellation::default())
            .unwrap();
        assert_eq!(out.values[0].value, "x-done");

        let cancel = Cancellation::default();
        let trigger = cancel.clone();
        let started = std::time::Instant::now();
        let worker = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            trigger.cancel();
        });
        assert!(
            sidecar
                .export(&env, &["tool", "slow"], "x", &cancel)
                .is_err()
        );
        worker.join().unwrap();
        assert!(started.elapsed() < Duration::from_secs(2));
    }
}
