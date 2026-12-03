//! `cargo <tab>`: run targets (binaries, examples) and build profiles of the
//! current workspace, from `cargo metadata` (cached per manifest mtime).
use crate::parse::TokenKind;
use crate::provider::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};
use telarterm_sys::command::run;

const TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, PartialEq)]
struct Target {
    package: String,
    name: String,
    /// "bin" or "example".
    kind: String,
}

type Cached = (Option<SystemTime>, Arc<Vec<Target>>);

#[derive(Default)]
pub struct Cargo {
    cache: Mutex<HashMap<PathBuf, Cached>>,
}

fn manifest(cwd: &Path) -> Option<PathBuf> {
    // The outermost Cargo.toml is the workspace root in the common layout.
    cwd.ancestors()
        .map(|d| d.join("Cargo.toml"))
        .filter(|p| p.is_file())
        .last()
}

fn parse_metadata(json: &str) -> Vec<Target> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for package in value["packages"].as_array().into_iter().flatten() {
        let pkg = package["name"].as_str().unwrap_or_default();
        for target in package["targets"].as_array().into_iter().flatten() {
            let kinds = target["kind"].as_array().into_iter().flatten();
            for kind in kinds.filter_map(|k| k.as_str()) {
                if kind == "bin" || kind == "example" {
                    out.push(Target {
                        package: pkg.to_string(),
                        name: target["name"].as_str().unwrap_or_default().to_string(),
                        kind: kind.to_string(),
                    });
                }
            }
        }
    }
    out.sort_by(|a, b| (&a.kind, &a.name).cmp(&(&b.kind, &b.name)));
    out
}

impl Cargo {
    fn targets(&self, cwd: &Path, cancel: &Cancellation) -> Arc<Vec<Target>> {
        let Some(manifest) = manifest(cwd) else {
            return Arc::default();
        };
        let mtime = std::fs::metadata(&manifest).and_then(|m| m.modified()).ok();
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((m, t)) = cache.get(&manifest)
            && *m == mtime
        {
            return t.clone();
        }
        drop(cache);
        let output = run(
            Command::new("cargo")
                .args([
                    "metadata",
                    "--no-deps",
                    "--offline",
                    "--format-version",
                    "1",
                ])
                .arg("--manifest-path")
                .arg(&manifest),
            TIMEOUT,
            cancel,
        );
        let targets = Arc::new(match output {
            Ok(out) if out.status.success() => {
                parse_metadata(&String::from_utf8_lossy(&out.stdout))
            }
            _ => Vec::new(),
        });
        cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        cache.insert(manifest, (mtime, targets.clone()));
        targets
    }
}

fn item(
    replacement: String,
    group: &str,
    description: String,
    kind: &str,
    package: Option<&str>,
    order: usize,
) -> Candidate {
    let mut c = Candidate::new(replacement.clone(), Kind::Target)
        .group(group)
        .describe(description.clone());
    c.boost = -(order.min(50) as i32);
    c.run = true;
    c.alt = Some(AltAction::new(
        "With RUST_LOG=debug",
        Action::Run(format!("RUST_LOG=debug cargo {replacement}")),
    ));
    let mut fields = vec![(Some("Type".to_string()), kind.to_string())];
    if let Some(package) = package {
        fields.push((Some("Package".into()), package.to_string()));
    }
    c.detail = Some(Arc::new(Detail {
        title: format!("cargo {replacement}"),
        badges: vec![(description, Tone::Neutral)],
        fields,
        lazy: None,
        primary: "Run".into(),
    }));
    c
}

impl CompletionProvider for Cargo {
    fn id(&self) -> &'static str {
        "cargo"
    }
    fn latency(&self, _: &Request) -> Latency {
        Latency::Async
    }
    fn applies(&self, req: &Request) -> bool {
        req.info.kind == TokenKind::Argument
            && req.command() == Some("cargo")
            && req.args().is_empty()
            && manifest(&req.ctx.cwd).is_some()
    }
    fn complete(&self, req: &Request, cancel: &Cancellation) -> anyhow::Result<Option<Batch>> {
        let targets = self.targets(&req.ctx.cwd, cancel);
        let mut items = Vec::new();
        let bins: Vec<_> = targets.iter().filter(|t| t.kind == "bin").collect();
        if bins.len() == 1 {
            let t = bins[0];
            items.push(item(
                "run".into(),
                "Run",
                format!("binary {}", t.name),
                "binary",
                Some(&t.package),
                0,
            ));
        }
        for (i, t) in targets.iter().enumerate() {
            let flag = if t.kind == "bin" {
                "--bin"
            } else {
                "--example"
            };
            let label = if t.kind == "bin" { "binary" } else { "example" };
            items.push(item(
                format!("run {flag} {}", t.name),
                "Run",
                format!("{label} · {}", t.package),
                label,
                Some(&t.package),
                i + 1,
            ));
        }
        for (i, (cmd, profile)) in [
            ("build", "dev profile"),
            ("build --release", "release profile"),
            ("check", "dev profile"),
            ("test", "test profile"),
            ("clippy", "lints"),
        ]
        .into_iter()
        .enumerate()
        {
            items.push(item(
                cmd.into(),
                "Build",
                profile.into(),
                "profile",
                None,
                i,
            ));
        }
        for c in &mut items {
            c.filter = Some(c.replacement.clone());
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

#[cfg(test)]
mod tests {
    #[test]
    fn metadata_targets() {
        let json = r#"{"packages":[{"name":"app","targets":[
            {"name":"telar","kind":["bin"]},{"name":"app","kind":["lib"]},
            {"name":"demo","kind":["example"]}]}]}"#;
        let t = super::parse_metadata(json);
        assert_eq!(t.len(), 2);
        assert_eq!(t[0].name, "telar");
        assert_eq!(t[1].kind, "example");
    }
}
