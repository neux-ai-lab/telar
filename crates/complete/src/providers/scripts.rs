//! `npm|pnpm|yarn|bun run <script>`: scripts from the nearest `package.json`.
use crate::parse::TokenKind;
use crate::provider::*;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const RUNNERS: &[&str] = &["npm", "pnpm", "yarn", "bun"];

pub struct Scripts;

/// Nearest `package.json` from `cwd` upwards.
fn manifest(cwd: &Path) -> Option<PathBuf> {
    cwd.ancestors()
        .map(|d| d.join("package.json"))
        .find(|p| p.is_file())
}

fn scripts(path: &Path) -> Vec<(String, String)> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Vec::new();
    };
    json.get("scripts")
        .and_then(|s| s.as_object())
        .map(|m| {
            m.iter()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string()))
                .collect()
        })
        .unwrap_or_default()
}

impl CompletionProvider for Scripts {
    fn id(&self) -> &'static str {
        "scripts"
    }
    fn latency(&self, _: &Request) -> Latency {
        Latency::Instant
    }
    fn applies(&self, req: &Request) -> bool {
        req.info.kind == TokenKind::Argument
            && req.command().is_some_and(|c| RUNNERS.contains(&c))
            && req.args() == ["run"]
    }
    fn complete(&self, req: &Request, _: &Cancellation) -> anyhow::Result<Option<Batch>> {
        let Some(path) = manifest(&req.ctx.cwd) else {
            return Ok(None);
        };
        let runner = req.command().unwrap_or("npm");
        let items = scripts(&path)
            .into_iter()
            .enumerate()
            .map(|(i, (name, command))| {
                let line = format!("{runner} run {}", crate::quote::escape(&name));
                let mut c = Candidate::new(crate::quote::escape(&name), Kind::Script)
                    .group("package.json scripts")
                    .describe(command.clone());
                c.display = name.clone();
                c.boost = -(i.min(50) as i32);
                c.run = true;
                c.alt = Some(AltAction::new(
                    "Run in new terminal",
                    Action::RunInNewTerminal(line),
                ));
                c.detail = Some(Arc::new(Detail {
                    title: name,
                    badges: vec![(runner.to_string(), Tone::Neutral)],
                    fields: vec![
                        (Some("Command".into()), command),
                        (Some("File".into()), path.display().to_string()),
                    ],
                    lazy: None,
                    primary: "Run".into(),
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
    fn reads_scripts_from_parent_manifest() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("package.json"),
            r#"{"scripts":{"dev":"vite","build":"vite build"}}"#,
        )
        .unwrap();
        let sub = dir.path().join("src");
        std::fs::create_dir(&sub).unwrap();
        let path = manifest(&sub).unwrap();
        let s = scripts(&path);
        assert!(s.contains(&("dev".into(), "vite".into())));
    }
}
