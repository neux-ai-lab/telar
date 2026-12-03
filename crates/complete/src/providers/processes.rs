//! `kill <pid>`: programs running in Telar terminals (published by the app) and the
//! user's other processes (`ps`).
use crate::parse::TokenKind;
use crate::provider::*;
use std::process::Command;
use std::sync::{Arc, RwLock};
use std::time::Duration;

const COMMANDS: &[&str] = &["kill"];
const MAX_OTHERS: usize = 500;

/// A foreground program in a Telar terminal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalProcess {
    pub pid: u32,
    pub command: String,
    pub terminal: String,
    pub terminal_id: i64,
}

pub type SharedProcesses = Arc<RwLock<Vec<TerminalProcess>>>;

pub struct Processes {
    terminals: SharedProcesses,
}

impl Processes {
    pub fn new(terminals: SharedProcesses) -> Self {
        Self { terminals }
    }
}

fn detail(title: &str, pid: u32, terminal: Option<&str>) -> Arc<Detail> {
    let mut fields = vec![(Some("PID".to_string()), pid.to_string())];
    if let Some(t) = terminal {
        fields.push((Some("Terminal".into()), t.to_string()));
    }
    Arc::new(Detail {
        title: title.to_string(),
        badges: vec![(
            if terminal.is_some() {
                "Telar"
            } else {
                "process"
            }
            .into(),
            if terminal.is_some() {
                Tone::Accent
            } else {
                Tone::Neutral
            },
        )],
        fields,
        lazy: None,
        primary: "Terminate".into(),
    })
}

impl CompletionProvider for Processes {
    fn id(&self) -> &'static str {
        "processes"
    }
    fn latency(&self, _: &Request) -> Latency {
        Latency::Async
    }
    fn applies(&self, req: &Request) -> bool {
        req.info.kind == TokenKind::Argument
            && req.command().is_some_and(|c| COMMANDS.contains(&c))
            && !req.info.current.value.starts_with('%')
    }
    fn complete(&self, req: &Request, cancel: &Cancellation) -> anyhow::Result<Option<Batch>> {
        let mut items = Vec::new();
        let own = self
            .terminals
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        for p in &own {
            let mut c = Candidate::new(p.pid.to_string(), Kind::Process)
                .group("Your terminals")
                .describe(format!("{} · {}", p.terminal, p.pid));
            c.display = p.command.clone();
            c.filter = Some(format!("{} {}", p.command, p.pid));
            c.boost = 100;
            c.run = true;
            c.alt = Some(AltAction::new(
                "Go to its terminal",
                Action::FocusTerminal(p.terminal_id),
            ));
            c.detail = Some(detail(&p.command, p.pid, Some(&p.terminal)));
            items.push(c);
        }
        let out = telarterm_sys::command::run(
            Command::new("ps").args(["-xo", "pid=,comm="]),
            Duration::from_secs(2),
            cancel,
        )?;
        let me = std::process::id();
        for line in String::from_utf8_lossy(&out.stdout)
            .lines()
            .take(MAX_OTHERS * 4)
        {
            let Some((pid, comm)) = line.trim().split_once(char::is_whitespace) else {
                continue;
            };
            let Ok(pid) = pid.parse::<u32>() else {
                continue;
            };
            if pid == me || own.iter().any(|p| p.pid == pid) {
                continue;
            }
            let name = comm.trim().rsplit('/').next().unwrap_or(comm).to_string();
            let mut c = Candidate::new(pid.to_string(), Kind::Process)
                .group("Other processes")
                .describe(pid.to_string());
            c.display = name.clone();
            c.filter = Some(format!("{name} {pid}"));
            c.run = true;
            c.detail = Some(detail(&name, pid, None));
            items.push(c);
            if items.len() >= MAX_OTHERS {
                break;
            }
        }
        Ok(Some(Batch {
            source: self.id(),
            needle: req.info.current.value.clone(),
            replace: req.token_range(),
            items,
            weight: super::weight::CONTEXT,
        }))
    }
}
