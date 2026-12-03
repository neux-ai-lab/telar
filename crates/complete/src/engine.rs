//! Orchestration: parse once per keystroke, run instant providers inline, hand
//! async providers to the caller's executor, then rank, dedup and derive ghost text.
//!
//! The engine is synchronous and thread-safe; the app decides where each part runs
//! and drops stale generations (a new keystroke cancels the previous `Cancellation`).
use crate::context::ShellContext;
use crate::highlight::{self, HlKind};
use crate::history::HistoryIndex;
use crate::parse::{TokenKind, parse};
use crate::provider::*;
use crate::providers::{
    agents::{AgentSpec, Agents},
    alias::Aliases,
    carapace::Carapace,
    cargo::Cargo,
    commands::Commands,
    env::EnvVars,
    files::Files,
    git::Git,
    processes::{Processes, SharedProcesses},
    recent::RecentDirs,
    scripts::Scripts,
    ssh::Ssh,
};
use crate::rank::{self, MAX_SUGGESTIONS};
use crate::sidecar::Sidecar;
use std::ops::Range;
use std::sync::{Arc, OnceLock, RwLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[derive(Default)]
pub struct EngineConfig {
    pub carapace: Option<Sidecar>,
    pub agents: Vec<AgentSpec>,
    pub history: Option<Arc<RwLock<HistoryIndex>>>,
    /// Programs running in the app's terminals, for `kill`.
    pub terminal_processes: Option<SharedProcesses>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Response {
    pub generation: u64,
    pub items: Vec<Suggestion>,
    /// Text to show after the cursor and insert on accept.
    pub ghost: Option<String>,
    /// Async providers still running for this generation.
    pub pending: usize,
}

pub struct Engine {
    providers: Vec<Arc<dyn CompletionProvider>>,
    commands: Arc<Commands>,
    history: Arc<RwLock<HistoryIndex>>,
    carapace: bool,
}

fn debug() -> bool {
    static DEBUG: OnceLock<bool> = OnceLock::new();
    *DEBUG.get_or_init(|| std::env::var_os("TELAR_DEBUG_COMPLETE").is_some())
}

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl Engine {
    pub fn new(config: EngineConfig) -> Self {
        let history = config.history.unwrap_or_default();
        let commands = Arc::new(Commands::new(history.clone()));
        let carapace = config.carapace.is_some();
        let mut providers: Vec<Arc<dyn CompletionProvider>> = vec![
            commands.clone(),
            Arc::new(Aliases),
            Arc::new(EnvVars),
            Arc::new(Files),
            Arc::new(Agents::new(config.agents)),
            Arc::new(Git::default()),
            Arc::new(Scripts),
            Arc::new(Cargo::default()),
            Arc::new(Ssh),
            Arc::new(RecentDirs::new(history.clone())),
            Arc::new(Processes::new(
                config.terminal_processes.unwrap_or_default(),
            )),
        ];
        if let Some(sidecar) = config.carapace {
            providers.push(Arc::new(Carapace::new(sidecar)));
        }
        Self {
            providers,
            commands,
            history,
            carapace,
        }
    }

    pub fn history(&self) -> &Arc<RwLock<HistoryIndex>> {
        &self.history
    }

    pub fn has_carapace(&self) -> bool {
        self.carapace
    }

    pub fn request(
        &self,
        line: &str,
        cursor: usize,
        ctx: Arc<ShellContext>,
        generation: u64,
    ) -> Arc<Request> {
        let info = parse(line, cursor);
        let expanded = expand_alias(&info, &ctx);
        Arc::new(Request {
            line: line.to_string(),
            cursor: info.current.range.end,
            ctx,
            info,
            expanded,
            generation,
        })
    }

    /// Applicable providers, split into (instant, async).
    #[allow(clippy::type_complexity)]
    pub fn plan(
        &self,
        req: &Request,
    ) -> (
        Vec<Arc<dyn CompletionProvider>>,
        Vec<Arc<dyn CompletionProvider>>,
    ) {
        self.providers
            .iter()
            .filter(|p| p.applies(req))
            .cloned()
            .partition(|p| p.latency(req) == Latency::Instant)
    }

    /// Runs one provider; failures are logged and yield nothing.
    pub fn run(
        provider: &dyn CompletionProvider,
        req: &Request,
        cancel: &Cancellation,
    ) -> Option<Batch> {
        let started = Instant::now();
        let result = provider.complete(req, cancel);
        if debug() {
            eprintln!(
                "telar complete: {} gen={} {:?} {}",
                provider.id(),
                req.generation,
                started.elapsed(),
                match &result {
                    Ok(Some(b)) => format!("{} items", b.items.len()),
                    Ok(None) => "none".into(),
                    Err(err) => format!("error: {err}"),
                }
            );
        }
        match result {
            Ok(batch) => batch,
            Err(err) => {
                if !cancel.is_cancelled() && debug() {
                    eprintln!("telar complete: {} failed: {err}", provider.id());
                }
                None
            }
        }
    }

    /// Instant part of a request: everything that answers inline.
    pub fn instant(&self, req: &Request) -> (Vec<Batch>, Vec<Arc<dyn CompletionProvider>>) {
        let (instant, pending) = self.plan(req);
        let none = Cancellation::default();
        let batches = instant
            .iter()
            .filter_map(|p| Self::run(p.as_ref(), req, &none))
            .collect();
        (batches, pending)
    }

    pub fn respond(&self, req: &Request, batches: &[Batch], pending: usize) -> Response {
        let items = rank::group(rank::rank(batches, MAX_SUGGESTIONS));
        let ghost = self.ghost(req, &items);
        Response {
            generation: req.generation,
            items,
            ghost,
            pending,
        }
    }

    /// History suggestion for the whole line first (fish/Warp style), else the top
    /// candidate when it extends what was typed.
    fn ghost(&self, req: &Request, items: &[Suggestion]) -> Option<String> {
        if req.cursor != req.line.len() || req.line.trim().is_empty() {
            return None;
        }
        let history = self.history.read().unwrap_or_else(|e| e.into_inner());
        if let Some(line) = history.suggest(&req.line, &req.ctx.cwd, now()) {
            return Some(line[req.line.len()..].to_string());
        }
        drop(history);
        let top = items.first()?;
        let typed = req.line.get(top.replace.clone())?;
        if typed.is_empty() || top.replace.end != req.line.len() {
            return None;
        }
        top.candidate
            .replacement
            .strip_prefix(typed)
            .filter(|rest| !rest.is_empty())
            .map(str::to_string)
    }

    /// Ctrl-R / history menu: whole lines matching what was typed.
    pub fn history_menu(&self, req: &Request) -> Response {
        let history = self.history.read().unwrap_or_else(|e| e.into_inner());
        let items = history
            .search(req.line.trim(), &req.ctx.cwd, now(), MAX_SUGGESTIONS)
            .into_iter()
            .map(|(command, score)| {
                let indices = rank::score(req.line.trim(), command)
                    .map(|(_, i)| i)
                    .unwrap_or_default();
                Suggestion {
                    candidate: Candidate::new(command, Kind::History),
                    source: "history",
                    replace: 0..req.line.len(),
                    score: score as i64,
                    indices,
                }
            })
            .collect();
        Response {
            generation: req.generation,
            items,
            ghost: None,
            pending: 0,
        }
    }

    /// Highlight spans; command words are marked valid or not for this session.
    pub fn highlight(&self, line: &str, ctx: &ShellContext) -> Vec<(Range<usize>, HlKind, bool)> {
        highlight::highlights(line)
            .into_iter()
            .map(|h| {
                let valid = h.kind != HlKind::Command
                    || line
                        .get(h.range.clone())
                        .is_some_and(|name| self.is_command(name, ctx));
                (h.range, h.kind, valid)
            })
            .collect()
    }

    pub fn is_command(&self, name: &str, ctx: &ShellContext) -> bool {
        self.commands.is_command(name, ctx)
    }
}

/// `gco ma` with `gco='git checkout'` → words `git checkout` (one level, no recursion).
fn expand_alias(info: &crate::parse::LineInfo, ctx: &ShellContext) -> Option<Expanded> {
    if info.kind == TokenKind::Command {
        return None;
    }
    let index = info.command?;
    let name = &info.words[index].value;
    let value = ctx
        .abbreviations
        .get(name)
        .or_else(|| ctx.aliases.get(name))?;
    let mut words = shell_words::split(value).ok()?;
    if words.is_empty() {
        return None;
    }
    words.extend(info.words[index + 1..].iter().map(|w| w.value.clone()));
    Some(Expanded { words })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::HistoryEntry;
    use std::collections::BTreeMap;

    fn ctx(cwd: &std::path::Path) -> Arc<ShellContext> {
        let mut aliases = BTreeMap::new();
        aliases.insert("gco".to_string(), "git checkout".to_string());
        Arc::new(ShellContext {
            cwd: cwd.into(),
            path: crate::context::split_path("/usr/bin:/bin").into(),
            aliases: Arc::new(aliases),
            env_names: vec!["HOME".to_string(), "HOSTNAME".to_string()].into(),
            ..Default::default()
        })
    }

    fn complete(engine: &Engine, line: &str, ctx: Arc<ShellContext>) -> Response {
        let req = engine.request(line, line.len(), ctx, 1);
        let (mut batches, pending) = engine.instant(&req);
        let none = Cancellation::default();
        batches.extend(
            pending
                .iter()
                .filter_map(|p| Engine::run(p.as_ref(), &req, &none)),
        );
        engine.respond(&req, &batches, 0)
    }

    #[test]
    fn end_to_end_commands_variables_files_and_ghost() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("notes.txt"), "").unwrap();
        let engine = Engine::new(EngineConfig::default());
        let ctx = ctx(dir.path());

        let r = complete(&engine, "l", ctx.clone());
        assert!(r.items.iter().any(|s| s.candidate.display == "ls"));
        let r = complete(&engine, "echo $HO", ctx.clone());
        assert_eq!(r.items[0].candidate.replacement, "HOME");
        assert_eq!(r.items[0].replace, 6..8);
        let r = complete(&engine, "cat no", ctx.clone());
        assert_eq!(r.items[0].candidate.replacement, "notes.txt");
        assert_eq!(r.ghost.as_deref(), Some("tes.txt"));

        // After the first (async) PATH scan, commands answer inline.
        let req = engine.request("l", 1, ctx.clone(), 2);
        let (instant, _) = engine.plan(&req);
        assert!(instant.iter().any(|p| p.id() == "commands"));

        engine.history().write().unwrap().push(HistoryEntry {
            command: "cat notes.txt | wc -l".into(),
            cwd: Some(dir.path().into()),
            ts: now(),
            exit: Some(0),
        });
        let r = complete(&engine, "cat no", ctx.clone());
        assert_eq!(r.ghost.as_deref(), Some("tes.txt | wc -l"));
        let req = engine.request("wc", 2, ctx.clone(), 3);
        assert_eq!(
            engine.history_menu(&req).items[0].candidate.replacement,
            "cat notes.txt | wc -l"
        );
    }

    #[test]
    fn aliases_expand_for_external_completers_and_highlight_validity() {
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::new(EngineConfig::default());
        let ctx = ctx(dir.path());
        let req = engine.request("gco ma", 6, ctx.clone(), 1);
        assert_eq!(req.command(), Some("git"));
        assert_eq!(req.args(), ["checkout"]);
        let hl = engine.highlight("ls | nosuchcommand-xyz", &ctx);
        let commands: Vec<_> = hl.iter().filter(|h| h.1 == HlKind::Command).collect();
        assert!(commands[0].2);
        assert!(!commands[1].2);
    }

    #[test]
    fn completes_live_shell_aliases_functions_and_fish_abbreviations() {
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::new(EngineConfig::default());
        let state = format!(
            "shell\tfish\ncwd\t{}\naliasdef-begin\nalias zz_alias 'git status'\naliasdef-end\nfunction-begin\nzz_helper\nzz_alias\n_hidden_helper\nfunction-end\nabbr\tzz_checkout\tgit checkout\nend\n",
            dir.path().display()
        );
        let ctx = Arc::new(ShellContext::from_state(&state, None).unwrap());
        let response = complete(&engine, "zz_", ctx.clone());
        let rows: Vec<_> = response
            .items
            .iter()
            .map(|item| {
                assert_eq!(item.replace, 0..3);
                (
                    item.group(),
                    item.candidate.display.as_str(),
                    item.candidate.replacement.as_str(),
                )
            })
            .collect();
        assert!(rows.contains(&("Aliases", "zz_alias", "zz_alias")));
        assert!(rows.contains(&("Shell functions", "zz_helper", "zz_helper")));
        assert!(rows.contains(&("Abbreviations", "zz_checkout", "git checkout")));
        assert_eq!(rows.iter().filter(|row| row.1 == "zz_alias").count(), 1);
        assert!(engine.is_command("zz_helper", &ctx));
        assert!(engine.is_command("zz_checkout", &ctx));
        let req = engine.request("zz_checkout ma", 14, ctx, 1);
        assert_eq!(req.command(), Some("git"));
        assert_eq!(req.args(), ["checkout"]);
    }
}
