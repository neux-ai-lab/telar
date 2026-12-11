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
    pub agent_cwd: Option<PathBuf>,
    pub running_command: Option<String>,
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
    /// Leader of the owner terminal's foreground job, when that job was started by
    /// the terminal's own shell and the listener belongs to it.
    pub job: Option<sys::ProcessIdentity>,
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

/// Show only an executable name and known, literal subcommands. Never copy free-form argv.
/// A known agent shows its name: native Claude Code's process is named by its version.
fn running_command(process: &ProcInfo, registry: &Registry) -> Option<String> {
    if let Some(agent) = registry.match_process(process) {
        return Some(agent.name.clone());
    }
    let executable = process.name.trim();
    if executable.is_empty() || is_shell(executable) {
        return None;
    }
    // Wrangler is often launched through `env`, `npx` and Node wrappers. Report
    // the known deploy operation without exposing account IDs, project names or argv.
    let has_wrangler = process.args.iter().any(|arg| {
        std::path::Path::new(arg)
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name == "wrangler" || name.starts_with("wrangler@"))
    });
    let deploys_pages = process
        .args
        .windows(2)
        .any(|args| args[0] == "pages" && args[1] == "deploy");
    if has_wrangler && deploys_pages {
        return Some("wrangler pages deploy".into());
    }
    let program = if executable == "rustup"
        && process.args.first().is_some_and(|arg| {
            std::path::Path::new(arg)
                .file_name()
                .is_some_and(|base| base == "cargo")
        }) {
        "cargo"
    } else {
        executable
    };
    let known: &[&str] = match program {
        "cargo" => &[
            "build", "check", "clippy", "doc", "fmt", "run", "test", "bench", "clean", "update",
        ],
        "go" => &[
            "build", "test", "run", "vet", "fmt", "mod", "generate", "install",
        ],
        _ => &[],
    };
    let label: String = program
        .chars()
        .filter(|ch| !ch.is_control())
        .take(48)
        .collect();
    if label.is_empty() {
        return None;
    }
    Some(
        match process
            .args
            .get(1)
            .map(String::as_str)
            .filter(|arg| known.contains(arg))
        {
            Some(subcommand) => format!("{label} {subcommand}"),
            None => label,
        },
    )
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
    // Listener PID -> (terminal, leader of the foreground job it belongs to).
    let mut pid_job: HashMap<u32, (i64, u32)> = HashMap::new();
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
        // Only a job the terminal's own shell started; one started by a nested
        // shell or another program is not what that shell would run again.
        if let Some(leader) = fg.first().filter(|leader| leader.ppid == shell) {
            for process in &fg {
                pid_job.insert(process.pid, (t.term_id, leader.pid));
            }
        }
        // A nested shell in the foreground (e.g. `bash`) counts as idle too.
        let fg = if fg
            .first()
            .is_some_and(|p| is_shell(&p.name) && fg.len() == 1)
        {
            vec![]
        } else {
            fg
        };
        let agent_cwd = registry
            .detect(&fg)
            .and_then(|(_, agent)| sys::cwd(agent.pid));
        let running_command = fg
            .iter()
            .find_map(|p| running_command(p, registry))
            .or_else(|| {
                if is_login {
                    return None;
                }
                sys::info(t.shell_pid)
                    .as_ref()
                    .and_then(|p| running_command(p, registry))
            });
        res.terms.insert(
            t.term_id,
            TermScan {
                fg,
                cwd: sys::cwd(shell),
                agent_cwd,
                running_command,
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
        let owner = pid_owner
            .get(&lp.pid)
            .copied()
            .or_else(|| sys::owning_root(lp.pid, &roots));
        // Hide background agent bridges, but keep listeners started by an agent
        // running in a Telar terminal attached to that session.
        if !should_include_listener(registry, &info) {
            continue;
        }
        let Some(identity) = sys::identity(lp.pid) else {
            continue;
        };
        let job = pid_job
            .get(&lp.pid)
            .filter(|(term, _)| owner == Some(*term))
            .and_then(|(_, leader)| sys::identity(*leader));
        res.ports.push(PortInfo {
            port: lp.port,
            pid: lp.pid,
            identity,
            name: info.name.clone(),
            cmd: short_cmd(&info),
            owner,
            cwd: sys::cwd(lp.pid),
            job,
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

fn should_include_listener(registry: &Registry, process: &ProcInfo) -> bool {
    // A server spawned by an agent is a separate child process and remains visible;
    // the agent CLI's own bridge/control listener is not a user-facing server.
    !is_harness(registry, process)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn running_labels_include_only_known_subcommands() {
        let registry = Registry::builtin();
        let label = |name: &str, args: &[&str]| {
            running_command(
                &ProcInfo {
                    pid: 1,
                    ppid: 1,
                    name: name.to_owned(),
                    args: args.iter().map(|arg| (*arg).to_owned()).collect(),
                },
                &registry,
            )
        };
        // Native Claude Code's process is named by its version.
        assert_eq!(
            label("2.1.341", &["claude"]).as_deref(),
            Some("Claude Code")
        );
        assert_eq!(
            label("2.1.341", &["claude", "--resume", "id"]).as_deref(),
            Some("Claude Code")
        );
        assert_eq!(
            label("cargo", &["cargo", "test", "--token=secret"]).as_deref(),
            Some("cargo test")
        );
        assert_eq!(
            label("go", &["go", "build", "private.example"]).as_deref(),
            Some("go build")
        );
        assert_eq!(
            label("python3", &["python3", "secret.py"]).as_deref(),
            Some("python3")
        );
        assert_eq!(
            label("cargo", &["cargo", "custom-secret"]).as_deref(),
            Some("cargo")
        );
        assert_eq!(label("zsh", &["-zsh"]), None);
        assert_eq!(
            label(
                "env",
                &[
                    "env",
                    "CLOUDFLARE_ACCOUNT_ID=secret",
                    "npx",
                    "wrangler@4",
                    "pages",
                    "deploy",
                    "--project-name",
                    "private-project"
                ]
            )
            .as_deref(),
            Some("wrangler pages deploy")
        );
    }

    #[test]
    fn agent_process_ports_are_hidden_but_session_servers_are_visible() {
        let registry = Registry::builtin();
        let process = |name: &str, args: &[&str]| ProcInfo {
            pid: 7,
            ppid: 1,
            name: name.into(),
            args: args.iter().map(|a| a.to_string()).collect(),
        };
        let claude = process("claude", &["claude"]);
        let codex = process("node", &["node", "/x/bin/codex.js"]);
        let server = process("node", &["node", "server.js"]);
        assert!(!should_include_listener(&registry, &claude));
        assert!(!should_include_listener(&registry, &codex));
        assert!(should_include_listener(&registry, &server));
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

    #[test]
    fn listeners_in_a_foreground_job_started_by_the_shell_keep_its_leader() {
        use std::os::unix::process::CommandExt;
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        // The test process stands in for the terminal's shell; `nc` is a job
        // it started in its own process group, as a shell does.
        let mut server = std::process::Command::new("/usr/bin/nc")
            .args(["-l", "127.0.0.1", &port.to_string()])
            .process_group(0)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let listening = (0..100).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(20));
            sys::listening_ports(server.id())
                .iter()
                .any(|l| l.port == port)
        });
        let registry = Registry::builtin();
        let target = |fg_pid| ScanTarget {
            term_id: 7,
            shell_pid: std::process::id(),
            fg_pid,
        };
        let find = |result: ScanResult| result.ports.into_iter().find(|p| p.port == port);
        let in_job = find(scan(&[target(Some(server.id()))], &registry));
        let idle = find(scan(&[target(None)], &registry));
        let leader = sys::identity(server.id());
        server.kill().unwrap();
        server.wait().unwrap();
        assert!(listening, "nc never listened on {port}");
        let in_job = in_job.unwrap();
        assert_eq!(in_job.owner, Some(7));
        assert!(leader.is_some());
        assert_eq!(in_job.job, leader);
        // Owned, but not the foreground job: nothing Telar could run again.
        let idle = idle.unwrap();
        assert_eq!(idle.owner, Some(7));
        assert_eq!(idle.job, None);
    }
}
