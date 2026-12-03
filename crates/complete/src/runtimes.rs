//! Project runtime badges. The app calls this on its background executor.
use crate::{Cancellation, ShellContext};
use std::path::Path;
use std::process::Command;
use std::time::Duration;
use telarterm_sys::command::run;

const ANCESTOR_LIMIT: usize = 16;
const VERSION_TIMEOUT: Duration = Duration::from_millis(400);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Runtime {
    Rust,
    Node,
    Python,
    Go,
}

const RUNTIMES: [Runtime; 4] = [Runtime::Rust, Runtime::Node, Runtime::Python, Runtime::Go];

#[derive(Debug, PartialEq, Eq)]
pub struct RuntimeBadge {
    pub runtime: Runtime,
    /// None if a project marker was found but a version could not be confirmed.
    pub version: Option<String>,
}

impl Runtime {
    /// Stable identifier used in workspace references, independent of the UI label.
    pub fn key(self) -> &'static str {
        match self {
            Self::Rust => "rust",
            Self::Node => "node",
            Self::Python => "python",
            Self::Go => "go",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        RUNTIMES.into_iter().find(|r| r.key() == key)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Rust => "Rust",
            Self::Node => "Node.js",
            Self::Python => "Python",
            Self::Go => "Go",
        }
    }

    fn markers(self) -> &'static [&'static str] {
        match self {
            Self::Rust => &["Cargo.toml", "rust-toolchain.toml", "rust-toolchain"],
            Self::Node => &["package.json", ".node-version", ".nvmrc"],
            Self::Python => &[
                "pyproject.toml",
                ".python-version",
                "requirements.txt",
                "Pipfile",
            ],
            Self::Go => &["go.mod", "go.work"],
        }
    }

    fn programs(self) -> &'static [&'static str] {
        match self {
            Self::Rust => &["rustc"],
            Self::Node => &["node"],
            Self::Python => &["python3", "python"],
            Self::Go => &["go"],
        }
    }

    fn version(self, output: &str) -> Option<String> {
        output.lines().find_map(|line| {
            let line = line.trim();
            let value = match self {
                Self::Rust => line.strip_prefix("rustc ")?,
                Self::Node => line.strip_prefix('v')?,
                Self::Python => line.strip_prefix("Python ")?,
                Self::Go => line.strip_prefix("go version go")?,
            };
            let value = value.split_ascii_whitespace().next()?;
            let (major, rest) = value.split_once('.')?;
            if value.len() <= 32
                && !major.is_empty()
                && major.bytes().all(|b| b.is_ascii_digit())
                && rest.starts_with(|c: char| c.is_ascii_digit())
                && value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".+-".contains(&b))
            {
                Some(value.to_owned())
            } else {
                None
            }
        })
    }
}

/// The nearest directory with any recognized markers wins. Don't traverse a
/// repository boundary or infer a project from unrelated files in the home directory.
fn detect<'a>(cwd: &'a Path, home: Option<&Path>) -> Option<(&'a Path, Vec<Runtime>)> {
    if !cwd.is_absolute() {
        return None;
    }
    for dir in cwd.ancestors().take(ANCESTOR_LIMIT) {
        if Some(dir) == home {
            break;
        }
        let found: Vec<_> = RUNTIMES
            .into_iter()
            .filter(|runtime| {
                runtime
                    .markers()
                    .iter()
                    .any(|marker| dir.join(marker).is_file())
            })
            .collect();
        if !found.is_empty() {
            return Some((dir, found));
        }
        if dir.join(".git").exists() {
            break;
        }
    }
    None
}

pub fn probe(ctx: &ShellContext, cancel: &Cancellation) -> Vec<RuntimeBadge> {
    probe_with_timeout(ctx, cancel, VERSION_TIMEOUT)
}

fn probe_with_timeout(
    ctx: &ShellContext,
    cancel: &Cancellation,
    timeout: Duration,
) -> Vec<RuntimeBadge> {
    let Some((root, runtimes)) = detect(&ctx.cwd, ctx.home.as_deref()) else {
        return Vec::new();
    };
    // Never search relative PATH entries for automatic probes. Keep the symlink
    // path for invocation (rustup uses argv[0]), but reject targets in the project.
    let path = std::env::join_paths(ctx.path.iter().filter(|p| p.is_absolute()))
        .ok()
        .filter(|path| !path.is_empty());
    let root = root.canonicalize().ok();
    runtimes
        .into_iter()
        .take_while(|_| !cancel.is_cancelled())
        .map(|runtime| {
            let version = path
                .as_deref()
                .zip(root.as_deref())
                .and_then(|(path, root)| {
                    let exe = runtime
                        .programs()
                        .iter()
                        .find_map(|name| which::which_in(name, Some(path), &ctx.cwd).ok())?;
                    let target = exe.canonicalize().ok()?;
                    // mise shims can lazily install tools even when general
                    // auto-install is off. Probe concrete PATH entries only.
                    if target.starts_with(root) || target.file_name().is_some_and(|n| n == "mise") {
                        return None;
                    }
                    let mut command = Command::new(exe);
                    command
                        .arg(if runtime == Runtime::Go {
                            "version"
                        } else {
                            "--version"
                        })
                        .current_dir(&ctx.cwd)
                        .env_clear()
                        .env("PATH", path)
                        .env("LC_ALL", "C")
                        .env("RUSTUP_AUTO_INSTALL", "0")
                        .env("GOTOOLCHAIN", "path")
                        .env("MISE_AUTO_INSTALL", "false");
                    if let Some(home) = &ctx.home {
                        command.env("HOME", home);
                    }
                    let output = run(&mut command, timeout, cancel).ok()?;
                    output.status.success().then_some(())?;
                    runtime
                        .version(&String::from_utf8_lossy(&output.stdout))
                        .or_else(|| runtime.version(&String::from_utf8_lossy(&output.stderr)))
                });
            RuntimeBadge { runtime, version }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};

    #[test]
    fn detects_multiple_runtimes_at_nearest_root_and_stops_at_repo_boundary() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let src = root.join("src");
        fs::create_dir(&src).unwrap();
        for marker in ["Cargo.toml", "package.json", "pyproject.toml", "go.mod"] {
            fs::write(root.join(marker), "").unwrap();
        }
        assert_eq!(detect(&src, None).unwrap().1, RUNTIMES);
        fs::write(src.join(".git"), "").unwrap();
        assert!(detect(&src, None).is_none());
        fs::write(src.join("go.mod"), "").unwrap();
        assert_eq!(detect(&src, None).unwrap().1, [Runtime::Go]);
    }

    #[test]
    fn probes_session_path_and_skips_project_owned_executables() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        let bin = dir.path().join("bin");
        fs::create_dir(&project).unwrap();
        fs::create_dir(&bin).unwrap();
        for marker in ["package.json", "pyproject.toml", "go.mod"] {
            fs::write(project.join(marker), "").unwrap();
        }
        for (file, body) in [
            (bin.join("node"), "#!/bin/sh\nprintf 'v22.8.0\\n'\n"),
            (
                project.join("python3"),
                "#!/bin/sh\nprintf 'Python 9.9.9\\n'\n",
            ),
        ] {
            fs::write(&file, body).unwrap();
            fs::set_permissions(file, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let ctx = ShellContext {
            cwd: project.clone(),
            path: vec![project, bin].into(),
            ..Default::default()
        };
        // Exercise the real subprocess without tying the test to scheduler
        // latency. Production falls back to a name-only badge on timeout.
        let badges = probe_with_timeout(&ctx, &Cancellation::default(), Duration::from_secs(3));
        assert_eq!(badges[0].version.as_deref(), Some("22.8.0"));
        assert_eq!(badges[1].version, None);
        assert_eq!(badges[2].version, None);
        let cancel = Cancellation::default();
        cancel.cancel();
        assert!(probe(&ctx, &cancel).is_empty());
    }

    #[test]
    fn parses_real_version_formats_without_picking_up_error_messages() {
        assert_eq!(
            Runtime::Rust.version("rustc 1.90.0-nightly (hash)"),
            Some("1.90.0-nightly".into())
        );
        assert_eq!(
            Runtime::Python.version("Python 3.13.1"),
            Some("3.13.1".into())
        );
        assert_eq!(
            Runtime::Go.version("go version go1.25.2 darwin/arm64"),
            Some("1.25.2".into())
        );
        assert_eq!(Runtime::Node.version("version not installed"), None);
    }
}
