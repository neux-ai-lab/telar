//! Background scan: foreground processes, cwd and listening ports per terminal.

use std::collections::HashMap;
use std::path::PathBuf;

use telarterm_agents::Registry;
use telarterm_sys::{self as sys, ProcInfo};

#[derive(Clone, Copy)]
pub struct ScanTarget {
    pub term_id: i64,
    pub shell_pid: u32,
    pub fg_pid: Option<u32>,
}

#[derive(Clone, Debug, Default)]
pub struct TermScan {
    /// Foreground process group tree (leader first); empty when the shell is idle.
    pub fg: Vec<ProcInfo>,
    pub cwd: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PortInfo {
    pub port: u16,
    pub pid: u32,
    pub identity: sys::ProcessIdentity,
    pub name: String,
    /// Short command line for display.
    pub cmd: String,
    /// Telar terminal that owns the process (None = external).
    pub owner: Option<i64>,
    pub cwd: Option<PathBuf>,
}

#[derive(Default)]
pub struct ScanResult {
    pub terms: HashMap<i64, TermScan>,
    pub ports: Vec<PortInfo>,
}

fn short_cmd(p: &ProcInfo) -> String {
    // Arguments frequently contain API keys, bearer tokens or private prompts.
    // Process identity and ports remain available without displaying argv.
    p.args
        .first()
        .and_then(|arg| std::path::Path::new(arg).file_name())
        .map(|name| name.to_string_lossy().chars().take(48).collect())
        .unwrap_or_else(|| p.name.chars().take(48).collect())
}

const SHELLS: &[&str] = &[
    "zsh", "bash", "fish", "sh", "dash", "ksh", "tcsh", "nu", "login",
];

pub fn is_shell(name: &str) -> bool {
    SHELLS.contains(&name.trim_start_matches('-'))
}

pub fn scan(targets: &[ScanTarget], registry: &Registry) -> ScanResult {
    let mut res = ScanResult::default();
    let mut pid_owner: HashMap<u32, i64> = HashMap::new();
    for t in targets {
        let tree = sys::tree(t.shell_pid);
        for pid in &tree {
            pid_owner.insert(*pid, t.term_id);
        }
        // Default shell is spawned through `/usr/bin/login`; then the interactive shell is
        // its child. A configured `command` (e.g. fish) is the PTY child itself.
        let is_login = sys::name(t.shell_pid).is_some_and(|n| n == "login");
        let shell = if is_login {
            sys::children(t.shell_pid)
                .into_iter()
                .find(|p| sys::name(*p).is_some_and(|n| is_shell(&n)))
                .unwrap_or(t.shell_pid)
        } else {
            t.shell_pid
        };
        let fg: Vec<ProcInfo> = match t.fg_pid {
            Some(fg) if fg != t.shell_pid && fg != shell => {
                sys::tree(fg).into_iter().filter_map(sys::info).collect()
            }
            _ => vec![],
        };
        // A nested shell in the foreground (e.g. `bash`) counts as idle too.
        let fg = if fg
            .first()
            .is_some_and(|p| is_shell(&p.name) && fg.len() == 1)
        {
            vec![]
        } else {
            fg
        };
        res.terms.insert(
            t.term_id,
            TermScan {
                fg,
                cwd: sys::cwd(shell),
            },
        );
    }
    let roots: HashMap<u32, i64> = targets.iter().map(|t| (t.shell_pid, t.term_id)).collect();
    let mut seen = std::collections::HashSet::new();
    for lp in sys::all_listening_ports() {
        if !seen.insert((lp.port, lp.pid)) {
            continue;
        }
        let Some(info) = sys::info(lp.pid) else {
            continue;
        };
        // Agent harnesses (claude, codex, opencode…) open internal ports (IDE/MCP bridges):
        // they are not the user's servers, so they never show up as ports.
        if is_harness(registry, &info) {
            continue;
        }
        let Some(identity) = sys::identity(lp.pid) else {
            continue;
        };
        let owner = pid_owner
            .get(&lp.pid)
            .copied()
            .or_else(|| sys::owning_root(lp.pid, &roots));
        res.ports.push(PortInfo {
            port: lp.port,
            pid: lp.pid,
            identity,
            name: info.name.clone(),
            cmd: short_cmd(&info),
            owner,
            cwd: sys::cwd(lp.pid),
        });
    }
    // Same port can be bound by several pids (prefork servers): keep the first per port+owner.
    res.ports.sort_by_key(|p| (p.port, p.pid));
    res.ports
        .dedup_by(|a, b| a.port == b.port && a.owner == b.owner);
    res
}

/// True when the process is a known coding agent from `agents.toml`.
fn is_harness(registry: &Registry, process: &ProcInfo) -> bool {
    registry.match_process(process).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_harness_ports_are_hidden() {
        let registry = Registry::builtin();
        let process = |name: &str, args: &[&str]| ProcInfo {
            pid: 7,
            ppid: 1,
            name: name.into(),
            args: args.iter().map(|a| a.to_string()).collect(),
        };
        assert!(is_harness(&registry, &process("claude", &["claude"])));
        assert!(is_harness(
            &registry,
            &process("node", &["node", "/x/bin/codex.js"])
        ));
        assert!(!is_harness(
            &registry,
            &process("node", &["node", "server.js"])
        ));
        assert!(!is_harness(
            &registry,
            &process("bun", &["bun", "run", "dev"])
        ));
    }
    #[test]
    fn process_labels_never_include_secret_arguments() {
        let process = ProcInfo {
            pid: 42,
            ppid: 1,
            name: "agent".into(),
            args: vec![
                "/bin/agent".into(),
                "--token=secret".into(),
                "private-prompt".into(),
            ],
        };
        assert_eq!(short_cmd(&process), "agent");
    }
}
