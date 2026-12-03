//! `git checkout` / `git switch`: local and remote branches with their last commit,
//! ahead/behind counts and worktrees, from one `for-each-ref` and one
//! `worktree list` per repository (cached briefly).
use crate::cache::Lru;
use crate::parse::TokenKind;
use crate::provider::*;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;
use telarterm_sys::command::run;

const TIMEOUT: Duration = Duration::from_secs(2);
const SUBCOMMANDS: &[&str] = &["checkout", "switch", "co", "sw"];
const SEP: char = '\u{1f}';

#[derive(Clone, Debug, PartialEq)]
struct Branch {
    name: String,
    remote: bool,
    ts: i64,
    hash: String,
    subject: String,
    author: String,
    ahead: u32,
    behind: u32,
    head: bool,
}

#[derive(Clone, Debug)]
struct Repo {
    root: PathBuf,
    branches: Vec<Branch>,
    /// Branches checked out in a worktree other than `root`.
    worktrees: Vec<String>,
    /// `main` or `master`, for "changes vs".
    base: Option<String>,
}

pub struct Git {
    cache: Lru<PathBuf, Arc<Repo>>,
}

impl Default for Git {
    fn default() -> Self {
        Self {
            cache: Lru::new(16, Duration::from_secs(5)),
        }
    }
}

fn git(cwd: &Path, args: &[&str], cancel: &Cancellation) -> anyhow::Result<String> {
    let out = run(
        Command::new("git").args(args).current_dir(cwd),
        TIMEOUT,
        cancel,
    )?;
    anyhow::ensure!(out.status.success(), "git {} failed", args.join(" "));
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn parse_track(track: &str) -> (u32, u32) {
    let mut ahead = 0;
    let mut behind = 0;
    for part in track.split(',') {
        let mut it = part.split_whitespace();
        match (it.next(), it.next().and_then(|n| n.parse().ok())) {
            (Some("ahead"), Some(n)) => ahead = n,
            (Some("behind"), Some(n)) => behind = n,
            _ => {}
        }
    }
    (ahead, behind)
}

fn parse_refs(text: &str) -> Vec<Branch> {
    text.lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split(SEP).collect();
            let [refname, short, ts, hash, subject, author, track, head] = f[..] else {
                return None;
            };
            let remote = refname.starts_with("refs/remotes/");
            // `origin/HEAD` and bare remote names are not branches.
            if remote && (short.ends_with("/HEAD") || !short.contains('/')) {
                return None;
            }
            let (ahead, behind) = parse_track(track);
            Some(Branch {
                name: short.to_string(),
                remote,
                ts: ts.parse().unwrap_or(0),
                hash: hash.to_string(),
                subject: subject.to_string(),
                author: author.to_string(),
                ahead,
                behind,
                head: head == "*",
            })
        })
        .collect()
}

fn parse_worktrees(text: &str, root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut path = PathBuf::new();
    for line in text.lines() {
        if let Some(p) = line.strip_prefix("worktree ") {
            path = PathBuf::from(p);
        } else if let Some(b) = line.strip_prefix("branch refs/heads/")
            && path != root
        {
            out.push(b.to_string());
        }
    }
    out
}

impl Git {
    fn repo(&self, cwd: &Path, cancel: &Cancellation) -> anyhow::Result<Arc<Repo>> {
        let root = PathBuf::from(git(cwd, &["rev-parse", "--show-toplevel"], cancel)?.trim());
        if let Some(repo) = self.cache.get(&root) {
            return Ok(repo);
        }
        let format = [
            "%(refname)",
            "%(refname:short)",
            "%(committerdate:unix)",
            "%(objectname:short)",
            "%(subject)",
            "%(authorname)",
            "%(upstream:track,nobracket)",
            "%(HEAD)",
        ]
        .join("%1f");
        let refs = git(
            &root,
            &[
                "for-each-ref",
                "--sort=-committerdate",
                &format!("--format={format}"),
                "refs/heads",
                "refs/remotes",
            ],
            cancel,
        )?;
        let branches = parse_refs(&refs);
        let worktrees = git(&root, &["worktree", "list", "--porcelain"], cancel)
            .map(|t| parse_worktrees(&t, &root))
            .unwrap_or_default();
        let base = ["main", "master"]
            .into_iter()
            .find(|b| branches.iter().any(|x| !x.remote && x.name == *b))
            .map(str::to_string);
        let repo = Arc::new(Repo {
            root: root.clone(),
            branches,
            worktrees,
            base,
        });
        self.cache.insert(root, repo.clone());
        Ok(repo)
    }
}

fn candidate(repo: &Repo, b: &Branch, rank: usize, now: i64) -> Candidate {
    // `git checkout feature/x` creates a tracking branch for `origin/feature/x`.
    let local = if b.remote {
        b.name.split_once('/').map_or(b.name.as_str(), |(_, n)| n)
    } else {
        b.name.as_str()
    };
    let mut c = Candidate::new(crate::quote::escape(local), Kind::Branch);
    c.display = b.name.clone();
    c.group = Some(
        if b.remote {
            "Remote branches"
        } else {
            "Local branches"
        }
        .into(),
    );
    let age = crate::time::ago(b.ts, now);
    let mut track = String::new();
    if b.ahead > 0 {
        track.push_str(&format!("↑{} ", b.ahead));
    }
    if b.behind > 0 {
        track.push_str(&format!("↓{} ", b.behind));
    }
    c.description = Some(format!("{track}{age}"));
    let worktree = !b.remote && repo.worktrees.contains(&b.name);
    if worktree {
        c.tag = Some("worktree".into());
    } else if b.head {
        c.tag = Some("current".into());
    }
    // Most recent first among equally good matches; local before remote.
    c.boost = 40 - rank.min(40) as i32 - if b.remote { 20 } else { 0 };
    c.run = true;
    c.alt = Some(AltAction::new(
        "Open as worktree",
        Action::OpenWorktree {
            repo: repo.root.clone(),
            branch: local.to_string(),
        },
    ));
    let mut badges = Vec::new();
    if b.ahead > 0 {
        badges.push((format!("↑{} to push", b.ahead), Tone::Good));
    }
    if b.behind > 0 {
        badges.push((format!("↓{} to pull", b.behind), Tone::Warn));
    }
    badges.push((
        if b.remote { "remote" } else { "local" }.into(),
        Tone::Neutral,
    ));
    if worktree {
        badges.push(("worktree".into(), Tone::Accent));
    }
    let mut fields = vec![(Some("Last commit".to_string()), b.subject.clone())];
    let mut meta = vec![b.hash.clone(), age];
    if !b.author.is_empty() {
        meta.push(b.author.clone());
    }
    fields.push((None, meta.join(" · ")));
    let lazy = repo
        .base
        .as_ref()
        .filter(|base| **base != b.name)
        .map(|base| {
            (
                format!("Changes vs {base}"),
                Lazy::GitDiff {
                    repo: repo.root.clone(),
                    base: base.clone(),
                    branch: b.name.clone(),
                },
            )
        });
    c.detail = Some(Arc::new(Detail {
        title: b.name.clone(),
        badges,
        fields,
        lazy,
        primary: "Checkout here".into(),
    }));
    c
}

/// "+214 −38 · 7 files" for `base...branch`, or `None` when nothing differs.
pub fn diff_summary(repo: &Path, base: &str, branch: &str) -> Option<String> {
    let range = format!("{base}...{branch}");
    let out = git(
        repo,
        &["diff", "--shortstat", &range, "--"],
        &Cancellation::default(),
    )
    .ok()?;
    let (mut files, mut add, mut del) = (0, 0, 0);
    for part in out.trim().split(", ") {
        let n: u32 = part
            .split_whitespace()
            .next()
            .and_then(|n| n.parse().ok())
            .unwrap_or(0);
        if part.contains("file") {
            files = n;
        } else if part.contains("insertion") {
            add = n;
        } else if part.contains("deletion") {
            del = n;
        }
    }
    Some(if files == 0 {
        "no changes".into()
    } else {
        format!(
            "+{add} −{del} · {files} file{}",
            if files == 1 { "" } else { "s" }
        )
    })
}

impl CompletionProvider for Git {
    fn id(&self) -> &'static str {
        "git"
    }
    fn latency(&self, _: &Request) -> Latency {
        Latency::Async
    }
    fn applies(&self, req: &Request) -> bool {
        req.info.kind == TokenKind::Argument
            && req.command() == Some("git")
            && req
                .args()
                .first()
                .is_some_and(|sub| SUBCOMMANDS.contains(sub))
    }
    fn complete(&self, req: &Request, cancel: &Cancellation) -> anyhow::Result<Option<Batch>> {
        let repo = self.repo(&req.ctx.cwd, cancel)?;
        let now = crate::engine::now();
        let items = repo
            .branches
            .iter()
            .enumerate()
            .map(|(i, b)| candidate(&repo, b, i, now))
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
    fn parses_refs_and_tracking() {
        let line = |r: &str, s: &str, t: &str, h: &str| {
            [r, s, "100", "abc1234", "feat: x", "Kev", t, h].join("\u{1f}")
        };
        let text = [
            line("refs/heads/main", "main", "", "*"),
            line(
                "refs/heads/feature/a",
                "feature/a",
                "ahead 2, behind 1",
                " ",
            ),
            line("refs/remotes/origin/HEAD", "origin/HEAD", "", " "),
            line("refs/remotes/origin", "origin", "", " "),
            line("refs/remotes/origin/feature/b", "origin/feature/b", "", " "),
        ]
        .join("\n");
        let b = parse_refs(&text);
        assert_eq!(b.len(), 3);
        assert!(b[0].head);
        assert_eq!((b[1].ahead, b[1].behind), (2, 1));
        assert!(b[2].remote);
        let repo = Repo {
            root: "/r".into(),
            branches: b.clone(),
            worktrees: vec!["feature/a".into()],
            base: Some("main".into()),
        };
        let c = candidate(&repo, &b[2], 2, 200);
        assert_eq!(c.replacement, "feature/b");
        assert_eq!(c.group.as_deref(), Some("Remote branches"));
        let c = candidate(&repo, &b[1], 1, 200);
        assert_eq!(c.tag.as_deref(), Some("worktree"));
        assert!(c.detail.unwrap().lazy.is_some());
    }

    #[test]
    fn worktree_branches_exclude_the_main_checkout() {
        let text = "worktree /r\nHEAD 1\nbranch refs/heads/main\n\nworktree /w\nHEAD 2\nbranch refs/heads/feat\n";
        assert_eq!(parse_worktrees(text, Path::new("/r")), ["feat"]);
    }

    #[test]
    fn real_repository_lists_branches() {
        let dir = tempfile::tempdir().unwrap();
        let ok = |args: &[&str]| {
            Command::new("git")
                .args(args)
                .current_dir(dir.path())
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@t")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@t")
                .output()
                .is_ok_and(|o| o.status.success())
        };
        if !ok(&["init", "-q", "-b", "main"]) {
            return;
        }
        assert!(ok(&["commit", "-q", "--allow-empty", "-m", "init"]));
        assert!(ok(&["branch", "feature/x"]));
        let repo = Git::default()
            .repo(dir.path(), &Cancellation::default())
            .unwrap();
        let names: Vec<_> = repo.branches.iter().map(|b| b.name.as_str()).collect();
        assert!(names.contains(&"feature/x") && names.contains(&"main"));
        assert_eq!(repo.base.as_deref(), Some("main"));
        assert_eq!(
            diff_summary(&repo.root, "main", "feature/x").as_deref(),
            Some("no changes")
        );
    }
}
