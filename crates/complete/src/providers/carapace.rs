//! Subcommands, flags and argument values from the Carapace sidecar.
use crate::cache::Lru;
use crate::parse::TokenKind;
use crate::provider::*;
use crate::quote::quote;
use crate::sidecar::{Env, Export, Sidecar};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

const CACHE_ENTRIES: usize = 256;
/// Results depend on the filesystem and Git state: keep them briefly.
const CACHE_TTL: Duration = Duration::from_secs(10);

type Key = (PathBuf, Vec<String>, String);

pub struct Carapace {
    sidecar: Sidecar,
    completers: OnceLock<Option<HashSet<String>>>,
    cache: Lru<Key, Arc<Export>>,
}

impl Carapace {
    pub fn new(sidecar: Sidecar) -> Self {
        Self {
            sidecar,
            completers: OnceLock::new(),
            cache: Lru::new(CACHE_ENTRIES, CACHE_TTL),
        }
    }

    fn env<'a>(req: &'a Request) -> Env<'a> {
        Env {
            cwd: &req.ctx.cwd,
            path: req.ctx.path_var(),
            home: req.ctx.home.as_deref(),
        }
    }

    fn knows(&self, command: &str, req: &Request, cancel: &Cancellation) -> bool {
        let list = self.completers.get_or_init(|| {
            self.sidecar
                .list(&Self::env(req), cancel)
                .map_err(|err| eprintln!("telar: carapace --list failed: {err}"))
                .ok()
        });
        // If listing failed, still try: unknown commands just return nothing.
        list.as_ref().is_none_or(|l| l.contains(command))
    }
}

impl CompletionProvider for Carapace {
    fn id(&self) -> &'static str {
        "carapace"
    }
    fn latency(&self, _: &Request) -> Latency {
        Latency::Async
    }
    fn applies(&self, req: &Request) -> bool {
        matches!(req.info.kind, TokenKind::Argument | TokenKind::Flag)
            && req.command().is_some()
            && self.completers.get().is_none_or(|l| {
                l.as_ref()
                    .is_none_or(|l| l.contains(req.command().unwrap_or("")))
            })
    }
    fn complete(&self, req: &Request, cancel: &Cancellation) -> anyhow::Result<Option<Batch>> {
        let Some(command) = req.command() else {
            return Ok(None);
        };
        // Path-like commands complete by basename (`/usr/bin/git` → `git`).
        let command = command.rsplit('/').next().unwrap_or(command);
        if !self.knows(command, req, cancel) {
            return Ok(None);
        }
        let mut words: Vec<String> = vec![command.to_string()];
        words.extend(req.args().into_iter().map(str::to_string));
        let current = req.info.current.value.clone();
        let key = (req.ctx.cwd.clone(), words.clone(), current.clone());
        let export = match self.cache.get(&key) {
            Some(export) => export,
            None => {
                let refs: Vec<&str> = words.iter().map(String::as_str).collect();
                let export =
                    Arc::new(
                        self.sidecar
                            .export(&Self::env(req), &refs, &current, cancel)?,
                    );
                self.cache.insert(key, export.clone());
                export
            }
        };
        let token = &req.info.current;
        let items = export
            .values
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let space = export.wants_space(&v.value);
                let kind = if v.value.starts_with('-') {
                    Kind::Flag
                } else if v.value.ends_with('/') {
                    Kind::Directory
                } else if v.tag.contains("command") {
                    Kind::Subcommand
                } else {
                    Kind::Argument
                };
                let mut c = Candidate::new(quote(&v.value, token.quote, !space), kind)
                    .describe(v.description.clone());
                if !v.display.is_empty() {
                    c.display = v.display.clone();
                }
                c.filter = Some(v.value.clone());
                c.append_space = space;
                // Keep Carapace's own order among equal scores.
                c.boost = -(i.min(500) as i32);
                c
            })
            .collect();
        Ok(Some(Batch {
            source: self.id(),
            needle: current,
            replace: req.token_range(),
            items,
            weight: super::weight::CARAPACE,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{context::ShellContext, parse::parse};

    /// Uses the pinned sidecar when `scripts/fetch-carapace.sh` has installed it.
    fn sidecar() -> Option<Sidecar> {
        let bin = std::env::var_os("TELAR_CARAPACE")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/debug/carapace")
            });
        bin.exists().then(|| Sidecar::new(bin, None))
    }

    #[test]
    fn real_sidecar_completes_git_subcommands_and_flags() {
        let Some(sidecar) = sidecar() else {
            eprintln!("skipped: carapace sidecar not installed");
            return;
        };
        let carapace = Carapace::new(sidecar);
        let ctx = Arc::new(ShellContext {
            cwd: std::env::temp_dir(),
            path: crate::context::split_path("/usr/bin:/bin").into(),
            ..Default::default()
        });
        let run = |line: &str| {
            let req = Request {
                line: line.into(),
                cursor: line.len(),
                ctx: ctx.clone(),
                info: parse(line, line.len()),
                expanded: None,
                generation: 0,
            };
            assert!(carapace.applies(&req));
            carapace
                .complete(&req, &Cancellation::default())
                .unwrap()
                .unwrap()
        };
        let batch = run("git chec");
        let checkout = batch
            .items
            .iter()
            .find(|c| c.replacement == "checkout")
            .expect("git checkout");
        assert_eq!(checkout.kind, Kind::Subcommand);
        assert!(checkout.description.is_some());
        let batch = run("ls --col");
        assert!(
            batch
                .items
                .iter()
                .any(|c| c.replacement.starts_with("--color"))
        );
        // Unknown commands are filtered by `--list` without spawning an export.
        let req = Request {
            line: "nosuchcmd-xyz a".into(),
            cursor: 15,
            ctx: ctx.clone(),
            info: parse("nosuchcmd-xyz a", 15),
            expanded: None,
            generation: 0,
        };
        assert!(
            carapace
                .complete(&req, &Cancellation::default())
                .unwrap()
                .is_none()
        );
    }
}
