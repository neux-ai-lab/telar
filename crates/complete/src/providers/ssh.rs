//! `ssh <host>`: hosts from `~/.ssh/config` (and files it `Include`s).
use crate::parse::TokenKind;
use crate::provider::*;
use std::path::Path;
use std::sync::Arc;

const COMMANDS: &[&str] = &["ssh", "mosh", "sftp"];

#[derive(Debug, Default, PartialEq)]
struct Host {
    alias: String,
    hostname: Option<String>,
    user: Option<String>,
    port: Option<String>,
}

fn parse(text: &str, dir: &Path, depth: usize, out: &mut Vec<Host>) {
    let mut current: Vec<usize> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = line
            .split_once(|c: char| c.is_whitespace() || c == '=')
            .map(|(k, v)| {
                (
                    k.to_ascii_lowercase(),
                    v.trim().trim_start_matches('=').trim(),
                )
            })
            .unwrap_or_default();
        match key.as_str() {
            "host" => {
                current.clear();
                for alias in value.split_whitespace() {
                    if alias.contains(['*', '?', '!']) {
                        continue;
                    }
                    current.push(out.len());
                    out.push(Host {
                        alias: alias.to_string(),
                        ..Default::default()
                    });
                }
            }
            "match" => current.clear(),
            "include" if depth < 2 => {
                for file in value.split_whitespace() {
                    let path = if let Some(rest) = file.strip_prefix("~/") {
                        dir.parent().unwrap_or(dir).join(rest)
                    } else {
                        dir.join(file)
                    };
                    if let Ok(text) = std::fs::read_to_string(path) {
                        parse(&text, dir, depth + 1, out);
                    }
                }
            }
            "hostname" | "user" | "port" => {
                for &i in &current {
                    let h = &mut out[i];
                    let slot = match key.as_str() {
                        "hostname" => &mut h.hostname,
                        "user" => &mut h.user,
                        _ => &mut h.port,
                    };
                    slot.get_or_insert_with(|| value.to_string());
                }
            }
            _ => {}
        }
    }
}

pub struct Ssh;

impl CompletionProvider for Ssh {
    fn id(&self) -> &'static str {
        "ssh"
    }
    fn latency(&self, _: &Request) -> Latency {
        Latency::Instant
    }
    fn applies(&self, req: &Request) -> bool {
        req.info.kind == TokenKind::Argument
            && req.command().is_some_and(|c| COMMANDS.contains(&c))
            && !req.info.current.value.contains('/')
    }
    fn complete(&self, req: &Request, _: &Cancellation) -> anyhow::Result<Option<Batch>> {
        let Some(home) = &req.ctx.home else {
            return Ok(None);
        };
        let dir = home.join(".ssh");
        let Ok(text) = std::fs::read_to_string(dir.join("config")) else {
            return Ok(None);
        };
        let mut hosts = Vec::new();
        parse(&text, &dir, 0, &mut hosts);
        let command = req.command().unwrap_or("ssh");
        let items = hosts
            .into_iter()
            .map(|h| {
                let target = h.hostname.clone().unwrap_or_else(|| h.alias.clone());
                let summary = match &h.user {
                    Some(user) => format!("{user} · {target}"),
                    None => target.clone(),
                };
                let mut c = Candidate::new(crate::quote::escape(&h.alias), Kind::Host)
                    .group("Hosts from ~/.ssh/config")
                    .describe(summary);
                c.display = h.alias.clone();
                c.run = true;
                c.alt = Some(AltAction::new(
                    "Connect in new terminal",
                    Action::RunInNewTerminal(format!(
                        "{command} {}",
                        crate::quote::escape(&h.alias)
                    )),
                ));
                let mut fields = vec![(Some("Host".to_string()), target)];
                if let Some(user) = h.user {
                    fields.push((Some("User".into()), user));
                }
                if let Some(port) = h.port {
                    fields.push((Some("Port".into()), port));
                }
                c.detail = Some(Arc::new(Detail {
                    title: h.alias,
                    badges: vec![(command.to_string(), Tone::Neutral)],
                    fields,
                    lazy: None,
                    primary: "Connect".into(),
                }));
                c
            })
            .collect();
        Ok(Some(Batch {
            source: self.id(),
            needle: req.info.current.value.clone(),
            replace: req.token_range(),
            items,
            weight: super::weight::CONTEXT,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hosts_skipping_patterns() {
        let mut out = Vec::new();
        parse(
            "Host *\n  User root\nHost web prod-db\n  HostName 10.0.0.1\n  User kev\nHost=gh\n  Port 22\n",
            Path::new("/nonexistent"),
            0,
            &mut out,
        );
        let names: Vec<_> = out.iter().map(|h| h.alias.as_str()).collect();
        assert_eq!(names, ["web", "prod-db", "gh"]);
        assert_eq!(out[1].hostname.as_deref(), Some("10.0.0.1"));
        assert_eq!(out[0].user.as_deref(), Some("kev"));
        assert_eq!(out[2].port.as_deref(), Some("22"));
    }
}
