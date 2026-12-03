//! Paths: one directory level per keystroke, `.gitignore`-aware via `ignore`.
//! Ignored entries are still offered, after the tracked ones.
use crate::parse::TokenKind;
use crate::provider::*;
use crate::quote::quote;
use std::collections::HashSet;
use std::ffi::OsString;

const MAX_ENTRIES: usize = 2_000;
/// Commands whose path arguments are directories.
const DIR_COMMANDS: &[&str] = &["cd", "pushd", "rmdir", "z", "zoxide", "mkdir"];
const IGNORED_PENALTY: i32 = -300;
const HIDDEN_PENALTY: i32 = -50;
/// Commands that move into the directory: ↵ runs them, rows show entry counts.
const ENTER_COMMANDS: &[&str] = &["cd", "pushd", "z"];
const MAX_COUNTED: usize = 200;
const COUNT_CAP: usize = 999;

fn entry_count(dir: &std::path::Path) -> Option<usize> {
    Some(std::fs::read_dir(dir).ok()?.take(COUNT_CAP + 1).count())
}

/// "12 files" / "999+ files".
pub fn count_label(n: usize) -> String {
    let plus = if n > COUNT_CAP { "+" } else { "" };
    let n = n.min(COUNT_CAP);
    format!("{n}{plus} {}", if n == 1 { "item" } else { "items" })
}

pub struct Files;

impl CompletionProvider for Files {
    fn id(&self) -> &'static str {
        "files"
    }
    fn latency(&self, _: &Request) -> Latency {
        // Directories can be slow (network mounts, huge folders).
        Latency::Async
    }
    fn applies(&self, req: &Request) -> bool {
        match req.info.kind {
            TokenKind::Argument | TokenKind::Redirect => true,
            // `./script`, `~/bin/x`, `/usr/local/bin/x`.
            TokenKind::Command => {
                let v = &req.info.current.value;
                v.contains('/') || v.starts_with('.') || v.starts_with('~')
            }
            TokenKind::Flag | TokenKind::Variable => false,
        }
    }
    fn complete(&self, req: &Request, cancel: &Cancellation) -> anyhow::Result<Option<Batch>> {
        let token = &req.info.current;
        let value = token.value.as_str();
        let (dir_value, base) = match value.rfind('/') {
            Some(i) => (&value[..=i], &value[i + 1..]),
            None if value == "~" => return Ok(None),
            None => ("", value),
        };
        let dir = if dir_value.is_empty() {
            req.ctx.cwd.clone()
        } else {
            req.ctx.resolve(dir_value)
        };
        let dirs_only = req.info.kind != TokenKind::Redirect
            && req.command().is_some_and(|c| DIR_COMMANDS.contains(&c));
        let executables_only = req.info.kind == TokenKind::Command;
        let show_hidden = base.starts_with('.');
        let enter = req.info.kind == TokenKind::Argument
            && req.command().is_some_and(|c| ENTER_COMMANDS.contains(&c));
        let mut counted = 0;

        // Pass 1: what `ignore` keeps (gitignore, global excludes, .ignore files).
        let mut kept: HashSet<OsString> = HashSet::new();
        let walker = ignore::WalkBuilder::new(&dir)
            .max_depth(Some(1))
            .hidden(!show_hidden)
            .follow_links(false)
            .build();
        for entry in walker.flatten().skip(1).take(MAX_ENTRIES) {
            kept.insert(entry.file_name().to_os_string());
        }
        if cancel.is_cancelled() {
            return Ok(None);
        }
        // Pass 2: everything else, ranked lower.
        let mut items = Vec::new();
        for entry in std::fs::read_dir(&dir)?.flatten().take(MAX_ENTRIES) {
            let name_os = entry.file_name();
            let Some(name) = name_os.to_str() else {
                continue;
            };
            let hidden = name.starts_with('.');
            if hidden && !show_hidden {
                continue;
            }
            // Follow symlinks so linked directories behave like directories.
            let meta = std::fs::metadata(entry.path());
            let is_dir = meta.as_ref().is_ok_and(|m| m.is_dir());
            if dirs_only && !is_dir {
                continue;
            }
            if executables_only && !is_dir {
                use std::os::unix::fs::PermissionsExt;
                if !meta.is_ok_and(|m| m.permissions().mode() & 0o111 != 0) {
                    continue;
                }
            }
            let full = format!("{dir_value}{name}{}", if is_dir { "/" } else { "" });
            let mut c = Candidate::new(
                quote(&full, token.quote, is_dir),
                if is_dir { Kind::Directory } else { Kind::File },
            );
            c.display = if is_dir {
                format!("{name}/")
            } else {
                name.to_string()
            };
            c.append_space = !is_dir;
            if !kept.contains(&name_os) {
                c.boost += IGNORED_PENALTY;
            }
            if hidden {
                c.boost += HIDDEN_PENALTY;
            }
            if enter {
                let path = entry.path();
                c.group = Some("In this folder".into());
                c.run = true;
                let count = (counted < MAX_COUNTED)
                    .then(|| entry_count(&path))
                    .flatten();
                counted += 1;
                c.description = count.map(count_label);
                c.alt = Some(AltAction::new(
                    "Open in Zed",
                    Action::OpenInZed(path.clone()),
                ));
                let mut fields = vec![(Some("Path".to_string()), path.display().to_string())];
                if let Some(n) = count {
                    fields.push((Some("Contents".into()), count_label(n)));
                }
                c.detail = Some(std::sync::Arc::new(Detail {
                    title: c.display.clone(),
                    badges: vec![("folder".into(), Tone::Neutral)],
                    fields,
                    lazy: None,
                    primary: "Enter".into(),
                }));
            }
            items.push(c);
        }
        Ok(Some(Batch {
            source: self.id(),
            needle: base.to_string(),
            replace: req.token_range(),
            items,
            weight: super::weight::FILES,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{context::ShellContext, parse::parse};
    use std::sync::Arc;

    fn request(line: &str, cwd: &std::path::Path) -> Request {
        Request {
            line: line.into(),
            cursor: line.len(),
            ctx: Arc::new(ShellContext {
                cwd: cwd.into(),
                ..Default::default()
            }),
            info: parse(line, line.len()),
            expanded: None,
            generation: 0,
        }
    }

    fn names(batch: &Batch) -> Vec<(String, i32)> {
        let mut v: Vec<_> = batch
            .items
            .iter()
            .map(|c| (c.replacement.clone(), c.boost))
            .collect();
        v.sort();
        v
    }

    #[test]
    fn lists_directories_quotes_and_ranks_ignored_last() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir(root.join(".git")).unwrap();
        std::fs::write(root.join(".gitignore"), "target/\n").unwrap();
        std::fs::create_dir(root.join("target")).unwrap();
        std::fs::create_dir(root.join("my dir")).unwrap();
        std::fs::write(root.join("my dir/inner.txt"), "").unwrap();
        std::fs::write(root.join("main.rs"), "").unwrap();

        let none = Cancellation::default();
        let batch = Files
            .complete(&request("cat ", root), &none)
            .unwrap()
            .unwrap();
        assert_eq!(
            names(&batch),
            [
                ("main.rs".into(), 0),
                ("my\\ dir/".into(), 0),
                ("target/".into(), IGNORED_PENALTY)
            ]
        );
        let batch = Files
            .complete(&request("cd ", root), &none)
            .unwrap()
            .unwrap();
        assert!(batch.items.iter().all(|c| c.kind == Kind::Directory));
        let batch = Files
            .complete(&request("cat 'my dir/in", root), &none)
            .unwrap()
            .unwrap();
        assert_eq!(batch.needle, "in");
        assert_eq!(names(&batch), [("'my dir/inner.txt'".into(), 0)]);
        assert_eq!(batch.replace, 4..14);
        let batch = Files
            .complete(&request("ls .", root), &none)
            .unwrap()
            .unwrap();
        assert!(batch.items.iter().any(|c| c.display == ".gitignore"));
    }
}
