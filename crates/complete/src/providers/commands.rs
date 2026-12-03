//! Executables on the session's `PATH` plus shell builtins, in command position.
//! The PATH scan is cached per PATH value and directory mtimes: the first scan
//! (thousands of stats) runs async; afterwards the provider is instant.
use crate::context::ShellContext;
use crate::history::HistoryIndex;
use crate::parse::TokenKind;
use crate::provider::*;
use std::collections::HashSet;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::SystemTime;

const MAX_EXECUTABLES: usize = 20_000;

#[derive(Clone)]
struct Scan {
    path: Arc<[PathBuf]>,
    mtimes: Vec<Option<SystemTime>>,
    names: Arc<HashSet<String>>,
}

pub struct Commands {
    scan: Mutex<Option<Scan>>,
    history: Arc<RwLock<HistoryIndex>>,
}

impl Commands {
    pub fn new(history: Arc<RwLock<HistoryIndex>>) -> Self {
        Self {
            scan: Mutex::new(None),
            history,
        }
    }

    fn mtimes(path: &[PathBuf]) -> Vec<Option<SystemTime>> {
        path.iter()
            .map(|d| std::fs::metadata(d).and_then(|m| m.modified()).ok())
            .collect()
    }

    /// Cached executables if still valid for this PATH.
    fn cached(&self, ctx: &ShellContext) -> Option<Arc<HashSet<String>>> {
        let scan = self.scan.lock().unwrap_or_else(|e| e.into_inner());
        let scan = scan.as_ref()?;
        (scan.path == ctx.path && scan.mtimes == Self::mtimes(&ctx.path))
            .then(|| scan.names.clone())
    }

    fn executables(&self, ctx: &ShellContext) -> Arc<HashSet<String>> {
        if let Some(names) = self.cached(ctx) {
            return names;
        }
        let mtimes = Self::mtimes(&ctx.path);
        let mut names = HashSet::new();
        'dirs: for dir in ctx.path.iter() {
            let Ok(entries) = std::fs::read_dir(dir) else {
                continue;
            };
            for entry in entries.flatten() {
                if names.len() >= MAX_EXECUTABLES {
                    break 'dirs;
                }
                let Ok(name) = entry.file_name().into_string() else {
                    continue;
                };
                if names.contains(&name) {
                    continue;
                }
                // Follows symlinks (Homebrew links everything).
                let executable = std::fs::metadata(entry.path())
                    .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
                if executable {
                    names.insert(name);
                }
            }
        }
        let names = Arc::new(names);
        *self.scan.lock().unwrap_or_else(|e| e.into_inner()) = Some(Scan {
            path: ctx.path.clone(),
            mtimes,
            names: names.clone(),
        });
        names
    }

    /// Whether `name` runs as a command in this session (for highlighting).
    pub fn is_command(&self, name: &str, ctx: &ShellContext) -> bool {
        if ctx.shell.builtins().contains(&name)
            || ctx.aliases.contains_key(name)
            || ctx.functions.contains(name)
            || ctx.abbreviations.contains_key(name)
        {
            return true;
        }
        if !name.contains('/')
            && let Some(names) = self.cached(ctx)
        {
            return names.contains(name);
        }
        which::which_in(name, Some(ctx.path_var()), &ctx.cwd).is_ok()
    }
}

/// Case-insensitive (ASCII) subsequence test, a superset of nucleo's fuzzy matches.
fn is_subsequence(needle: &str, haystack: &str) -> bool {
    let mut hay = haystack.chars().map(|c| c.to_ascii_lowercase());
    needle
        .chars()
        .map(|c| c.to_ascii_lowercase())
        .all(|n| hay.any(|h| h == n))
}

impl CompletionProvider for Commands {
    fn id(&self) -> &'static str {
        "commands"
    }
    fn latency(&self, req: &Request) -> Latency {
        if self.cached(&req.ctx).is_some() {
            Latency::Instant
        } else {
            Latency::Async
        }
    }
    fn applies(&self, req: &Request) -> bool {
        req.info.kind == TokenKind::Command && !req.info.current.value.contains('/')
    }
    fn complete(&self, req: &Request, cancel: &Cancellation) -> anyhow::Result<Option<Batch>> {
        let names = self.executables(&req.ctx);
        if cancel.is_cancelled() {
            return Ok(None);
        }
        let history = self.history.read().unwrap_or_else(|e| e.into_inner());
        let needle = &req.info.current.value;
        let builtins: HashSet<&str> = req.ctx.shell.builtins().iter().copied().collect();
        let builtin_label = format!("{} builtin", req.ctx.shell.name());
        let items: Vec<Candidate> = names
            .iter()
            .map(String::as_str)
            .filter(|n| !builtins.contains(n))
            .chain(builtins.iter().copied())
            // Allocation-free prefilter: a fuzzy match is at least a subsequence.
            .filter(|n| is_subsequence(needle, n))
            .map(|name| {
                let mut c = Candidate::new(crate::quote::escape(name), Kind::Command);
                c.display = name.to_string();
                c.boost = (history.command_uses(name).min(50) * 10) as i32;
                if builtins.contains(name) {
                    c.description = Some(builtin_label.clone());
                }
                c
            })
            .collect();
        Ok(Some(Batch {
            source: self.id(),
            needle: needle.clone(),
            replace: req.token_range(),
            items,
            weight: super::weight::COMMANDS,
        }))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn subsequence_prefilter() {
        assert!(super::is_subsequence("", "git"));
        assert!(super::is_subsequence("cgo", "cargo"));
        assert!(super::is_subsequence("CaR", "cargo"));
        assert!(!super::is_subsequence("gc", "cargo"));
    }
}
