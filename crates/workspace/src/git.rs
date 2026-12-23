//! Thin wrappers over the `git` CLI for worktree discovery and management.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use telarterm_sys::command::{self, Cancellation};

#[derive(Clone, Debug, Default)]
pub struct Client {
    cancellation: Cancellation,
}

impl Client {
    pub fn cancel(&self) {
        self.cancellation.cancel();
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Worktree {
    pub path: PathBuf,
    /// Short branch name, `None` when detached.
    pub branch: Option<String>,
    pub head: Option<String>,
    /// The main working tree (the repo itself).
    pub is_main: bool,
    pub locked: bool,
    pub prunable: bool,
}

impl Worktree {
    pub fn label(&self) -> String {
        match (&self.branch, &self.head) {
            (Some(b), _) => b.clone(),
            (None, Some(h)) => format!("detached {}", h.chars().take(7).collect::<String>()),
            _ => self
                .path
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default(),
        }
    }
}

pub fn parse_worktree_porcelain(out: &str) -> Vec<Worktree> {
    let mut list = Vec::new();
    for block in out.split("\n\n") {
        let mut wt: Option<Worktree> = None;
        for line in block.lines() {
            let (key, val) = line.split_once(' ').unwrap_or((line, ""));
            match key {
                "worktree" => {
                    wt = Some(Worktree {
                        path: PathBuf::from(val),
                        branch: None,
                        head: None,
                        is_main: list.is_empty(),
                        locked: false,
                        prunable: false,
                    })
                }
                "HEAD" => wt.iter_mut().for_each(|w| w.head = Some(val.to_string())),
                "branch" => wt.iter_mut().for_each(|w| {
                    w.branch = Some(val.trim_start_matches("refs/heads/").to_string())
                }),
                "locked" => wt.iter_mut().for_each(|w| w.locked = true),
                "prunable" => wt.iter_mut().for_each(|w| w.prunable = true),
                "bare" => wt = None,
                _ => {}
            }
        }
        if let Some(w) = wt {
            list.push(w);
        }
    }
    list
}

pub fn is_repo(dir: &Path) -> bool {
    dir.join(".git").exists()
}

/// Main working tree of the repository containing `dir` (same for all its worktrees).
pub fn main_repo(dir: &Path) -> Option<PathBuf> {
    Client::default().main_repo(dir)
}

/// Top-level of the repository containing `dir`.
pub fn toplevel(dir: &Path) -> Option<PathBuf> {
    Client::default().toplevel(dir)
}

pub fn worktrees(repo: &Path) -> Vec<Worktree> {
    Client::default().worktrees(repo)
}

fn parse_worktree_nul(out: &[u8]) -> Vec<Worktree> {
    use std::os::unix::ffi::OsStringExt;
    let mut list = Vec::new();
    let mut current: Option<Worktree> = None;
    for field in out.split(|byte| *byte == 0) {
        if field.is_empty() {
            if let Some(worktree) = current.take() {
                list.push(worktree);
            }
        } else if let Some(path) = field.strip_prefix(b"worktree ") {
            current = Some(Worktree {
                path: PathBuf::from(std::ffi::OsString::from_vec(path.to_vec())),
                branch: None,
                head: None,
                is_main: list.is_empty(),
                locked: false,
                prunable: false,
            });
        } else if field == b"bare" {
            current = None;
        } else if let Some(worktree) = current.as_mut() {
            if let Some(head) = field.strip_prefix(b"HEAD ") {
                worktree.head = Some(String::from_utf8_lossy(head).into_owned());
            } else if let Some(branch) = field.strip_prefix(b"branch refs/heads/") {
                worktree.branch = Some(String::from_utf8_lossy(branch).into_owned());
            } else if field == b"locked" || field.starts_with(b"locked ") {
                worktree.locked = true;
            } else if field == b"prunable" || field.starts_with(b"prunable ") {
                worktree.prunable = true;
            }
        }
    }
    if let Some(worktree) = current {
        list.push(worktree);
    }
    list
}

/// One path with uncommitted changes, as `git status --porcelain=v1 -z` reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileStatus {
    /// Relative to the working copy's top level, as git prints it.
    pub path: PathBuf,
    /// Staged state (git's first column); `' '` when the change is unstaged.
    pub index: char,
    /// Working-tree state (git's second column); `' '` when the index matches.
    pub worktree: char,
    /// Where a renamed or copied file came from.
    pub original: Option<PathBuf>,
}

impl FileStatus {
    pub fn is_untracked(&self) -> bool {
        self.index == '?' || self.worktree == '?'
    }
    /// Single letter for the file's state, preferring the working tree over the
    /// index: what the user would lose, not what is already staged.
    pub fn letter(&self) -> char {
        match (self.index, self.worktree) {
            ('?', _) | (_, '?') => '?',
            (_, 'M') | (_, 'T') => 'M',
            (_, 'D') => 'D',
            (_, 'A') => 'A',
            (index, _) if index != ' ' => index,
            (_, worktree) => worktree,
        }
    }
}

/// At most this many changed paths are reported; a repo in a worse state than
/// that is not reviewable file by file anyway.
pub const MAX_CHANGED: usize = 1_000;

fn parse_status_nul(out: &[u8]) -> Vec<FileStatus> {
    use std::os::unix::ffi::OsStringExt;
    let path_of = |bytes: &[u8]| PathBuf::from(std::ffi::OsString::from_vec(bytes.to_vec()));
    let mut list = Vec::new();
    let mut fields = out.split(|byte| *byte == 0).filter(|f| !f.is_empty());
    while let Some(field) = fields.next() {
        // `XY <path>`: two state columns, a space, then the path.
        let Some((state, path)) = field.split_at_checked(3) else {
            continue;
        };
        if state[2] != b' ' {
            continue;
        }
        let (index, worktree) = (state[0] as char, state[1] as char);
        // A rename or copy is followed by its source path in the next field.
        let original = matches!(index, 'R' | 'C') || matches!(worktree, 'R' | 'C');
        let original = original.then(|| fields.next().map(path_of)).flatten();
        list.push(FileStatus {
            path: path_of(path),
            index,
            worktree,
            original,
        });
        if list.len() == MAX_CHANGED {
            break;
        }
    }
    list
}

/// Added and removed lines per path, from `git diff --numstat -z`.
/// Binary files print `-` instead of numbers and are left out.
fn parse_numstat_nul(out: &[u8]) -> HashMap<PathBuf, (usize, usize)> {
    use std::os::unix::ffi::OsStringExt;
    let mut counts = HashMap::new();
    let mut fields = out.split(|byte| *byte == 0);
    while let Some(field) = fields.next() {
        let mut columns = field.splitn(3, |byte| *byte == b'\t');
        let (Some(added), Some(removed), Some(path)) =
            (columns.next(), columns.next(), columns.next())
        else {
            continue;
        };
        // A rename leaves the path empty and adds two fields: from, then to.
        let path = if path.is_empty() {
            fields.next();
            match fields.next() {
                Some(path) => path,
                None => break,
            }
        } else {
            path
        };
        let number = |bytes: &[u8]| std::str::from_utf8(bytes).ok()?.parse::<usize>().ok();
        if let (Some(added), Some(removed)) = (number(added), number(removed)) {
            let path = PathBuf::from(std::ffi::OsString::from_vec(path.to_vec()));
            counts.insert(path, (added, removed));
        }
    }
    counts
}

pub fn current_branch(dir: &Path) -> Option<String> {
    Client::default().current_branch(dir)
}

/// Default location for new worktrees: `<parent>/<repo>.worktrees/<branch>`.
pub fn default_worktree_path(repo: &Path, branch: &str) -> PathBuf {
    let mut name = repo
        .file_name()
        .unwrap_or(std::ffi::OsStr::new("repo"))
        .to_os_string();
    name.push(".worktrees");
    let safe: String = branch
        .chars()
        .map(|c| if c == '/' { '-' } else { c })
        .collect();
    repo.parent().unwrap_or(repo).join(name).join(safe)
}

/// `git worktree add`, creating `branch` if it doesn't exist yet.
pub fn add_worktree(repo: &Path, branch: &str) -> Result<PathBuf> {
    Client::default().add_worktree(repo, branch)
}

/// Git repositories directly inside `folder` (depth 1, plus `folder` itself).
pub fn discover_repos(folder: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if is_repo(folder) {
        out.push(folder.to_path_buf());
    }
    if let Ok(entries) = std::fs::read_dir(folder) {
        let mut dirs: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .filter(|p| {
                !p.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with('.'))
            })
            .filter(|p| p.join(".git").is_dir())
            .collect();
        dirs.sort();
        out.extend(dirs);
    }
    out
}

impl Client {
    fn execute(&self, command: &mut Command) -> Result<Vec<u8>> {
        let output = command::run(
            command.env("GIT_TERMINAL_PROMPT", "0"),
            std::time::Duration::from_secs(30),
            &self.cancellation,
        )
        .context("git subprocess failed")?;
        if !output.status.success() {
            bail!("{}", String::from_utf8_lossy(&output.stderr).trim());
        }
        Ok(output.stdout)
    }
    fn output(&self, dir: &Path, args: &[&str]) -> Result<Vec<u8>> {
        self.execute(Command::new("git").arg("-C").arg(dir).args(args))
    }
    fn git(&self, dir: &Path, args: &[&str]) -> Result<String> {
        Ok(String::from_utf8_lossy(&self.output(dir, args)?).into_owned())
    }
    fn path(&self, dir: &Path, args: &[&str]) -> Option<PathBuf> {
        use std::os::unix::ffi::OsStringExt;
        let mut bytes = self.output(dir, args).ok()?;
        if bytes.last() == Some(&b'\n') {
            bytes.pop();
        }
        Some(PathBuf::from(std::ffi::OsString::from_vec(bytes)))
    }
    pub fn main_repo(&self, dir: &Path) -> Option<PathBuf> {
        let common = self.path(
            dir,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        )?;
        if common.file_name().is_some_and(|n| n == ".git") {
            common.parent().map(Path::to_path_buf)
        } else {
            // bare repo or unusual layout
            self.toplevel(dir)
        }
    }
    pub fn toplevel(&self, dir: &Path) -> Option<PathBuf> {
        self.path(dir, &["rev-parse", "--show-toplevel"])
    }
    pub fn worktrees(&self, repo: &Path) -> Vec<Worktree> {
        let output = command::run(
            Command::new("git")
                .arg("-C")
                .arg(repo)
                .args(["worktree", "list", "--porcelain", "-z"])
                .env("GIT_TERMINAL_PROMPT", "0"),
            std::time::Duration::from_secs(30),
            &self.cancellation,
        );
        match output {
            Ok(out) if out.status.success() => parse_worktree_nul(&out.stdout),
            _ => Vec::new(),
        }
    }
    pub fn current_branch(&self, dir: &Path) -> Option<String> {
        self.git(dir, &["branch", "--show-current"])
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }
    pub fn add_worktree(&self, repo: &Path, branch: &str) -> Result<PathBuf> {
        // Validate before deriving a filesystem path or passing branch as an option.
        // This rejects traversal (..), absolute names, empty names and leading '-'.
        self.git(repo, &["check-ref-format", "--branch", branch])?;
        anyhow::ensure!(
            !branch.starts_with('@'),
            "branch shorthand is not supported"
        );
        let path = default_worktree_path(repo, branch);
        let exists = self
            .git(
                repo,
                &[
                    "rev-parse",
                    "--verify",
                    "--quiet",
                    &format!("refs/heads/{branch}"),
                ],
            )
            .is_ok();
        if exists {
            self.execute(
                Command::new("git")
                    .arg("-C")
                    .arg(repo)
                    .args(["worktree", "add"])
                    .arg(&path)
                    .arg(branch),
            )?;
        } else {
            self.execute(
                Command::new("git")
                    .arg("-C")
                    .arg(repo)
                    .args(["worktree", "add", "-b", branch])
                    .arg(&path),
            )?;
        }
        Ok(path)
    }
    /// Every path with uncommitted changes in a working copy, tracked or not.
    /// Untracked directories stay collapsed (git's `normal` mode), so a fresh
    /// folder is one row instead of thousands.
    pub fn status(&self, dir: &Path) -> Result<Vec<FileStatus>> {
        let out = self.output(
            dir,
            &[
                // Scans repeat in the background: they must never hold the
                // index lock an agent needs to commit.
                "--no-optional-locks",
                "status",
                "--porcelain=v1",
                "-z",
                "--untracked-files=normal",
                "--no-column",
            ],
        )?;
        Ok(parse_status_nul(&out))
    }

    /// Added and removed lines of every tracked file changed since `HEAD`,
    /// staged or not. Untracked files have none.
    pub fn changed_lines(&self, dir: &Path) -> Result<HashMap<PathBuf, (usize, usize)>> {
        let out = self.output(
            dir,
            &[
                "--no-optional-locks",
                "diff",
                "--numstat",
                "-z",
                "--no-ext-diff",
                "HEAD",
            ],
        )?;
        Ok(parse_numstat_nul(&out))
    }

    /// Unified diff of one file against `HEAD`, so both staged and unstaged
    /// changes show up. `Ok(None)` means Git has nothing to compare: the file
    /// is untracked, and the caller knows its content already.
    pub fn diff_file(&self, dir: &Path, path: &Path) -> Result<Option<String>> {
        let mut command = Command::new("git");
        command
            .arg("-C")
            .arg(dir)
            .args([
                "diff",
                "--no-color",
                "--no-ext-diff",
                "--unified=3",
                "HEAD",
                "--",
            ])
            .arg(path);
        let out = String::from_utf8_lossy(&self.execute(&mut command)?).into_owned();
        Ok((!out.trim().is_empty()).then_some(out))
    }

    /// Files with uncommitted changes (tracked or untracked) in a working copy.
    /// Read-only: Telar never removes worktrees, branches or their folders.
    pub fn uncommitted(&self, dir: &Path) -> Result<usize> {
        Ok(self
            .git(dir, &["status", "--porcelain"])?
            .lines()
            .filter(|l| !l.trim().is_empty())
            .count())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numstat_reads_counts_renames_and_skips_binaries() {
        let out = b"12\t3\tsrc/a b.rs\0-\t-\tlogo.png\x005\t0\t\0old.rs\0new.rs\x001\t1\tz\0";
        let counts = parse_numstat_nul(out);
        assert_eq!(counts.len(), 3);
        assert_eq!(counts[Path::new("src/a b.rs")], (12, 3));
        assert_eq!(counts[Path::new("new.rs")], (5, 0));
        assert_eq!(counts[Path::new("z")], (1, 1));
        assert!(parse_numstat_nul(b"").is_empty());
    }

    #[test]
    fn client_cancellation_is_shared_and_refuses_mutation() {
        let client = Client::default();
        let worker = client.clone();
        client.cancel();
        let dir = tempfile::tempdir().unwrap();
        assert!(worker.add_worktree(dir.path(), "feature").is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn nul_porcelain_preserves_non_utf8_and_quoted_paths() {
        use std::os::unix::ffi::OsStrExt;
        let out = b"worktree /tmp/a\n\"b\xff\0HEAD abc123\0branch refs/heads/main\0\0";
        let trees = parse_worktree_nul(out);
        assert_eq!(trees.len(), 1);
        assert_eq!(trees[0].path.as_os_str().as_bytes(), b"/tmp/a\n\"b\xff");
        assert_eq!(trees[0].branch.as_deref(), Some("main"));
    }

    #[test]
    fn status_reads_states_renames_and_non_utf8_paths() {
        use std::os::unix::ffi::OsStrExt;
        let out = b" M src/app.rs\0A  src/new.rs\0?? notes/\0R  dst.rs\0src.rs\0 D gone.rs\0UU both.rs\0?? wei\xffrd.rs\0";
        let files = parse_status_nul(out);
        assert_eq!(files.len(), 7);
        assert_eq!(files[0].path, PathBuf::from("src/app.rs"));
        assert_eq!((files[0].index, files[0].worktree), (' ', 'M'));
        assert_eq!(files[0].letter(), 'M');
        assert_eq!(files[1].letter(), 'A');
        assert!(!files[1].is_untracked());
        assert!(files[2].is_untracked() && files[2].letter() == '?');
        assert_eq!(files[3].original, Some(PathBuf::from("src.rs")));
        assert_eq!(files[3].letter(), 'R');
        assert_eq!(files[4].letter(), 'D');
        assert_eq!(files[5].letter(), 'U');
        assert_eq!(files[6].path.as_os_str().as_bytes(), b"wei\xffrd.rs");
    }

    #[test]
    fn status_ignores_malformed_records_and_caps_the_list() {
        assert!(parse_status_nul(b"\0").is_empty());
        assert!(parse_status_nul(b"M\0").is_empty());
        // No space after the two state columns: not a status record.
        assert!(parse_status_nul(b"MMsrc.rs\0").is_empty());
        let many: Vec<u8> = (0..MAX_CHANGED + 10)
            .flat_map(|i| format!(" M f{i}\0").into_bytes())
            .collect();
        assert_eq!(parse_status_nul(&many).len(), MAX_CHANGED);
    }

    #[test]
    fn parses_porcelain() {
        let out = "worktree /src/app\nHEAD abc123\nbranch refs/heads/main\n\nworktree /src/app.worktrees/feat-x\nHEAD def456\nbranch refs/heads/feat/x\nlocked\n\nworktree /src/app.worktrees/tmp\nHEAD 0123456789\ndetached\nprunable gitdir file points to non-existent location\n";
        let w = parse_worktree_porcelain(out);
        assert_eq!(w.len(), 3);
        assert!(w[0].is_main && !w[1].is_main);
        assert_eq!(w[1].branch.as_deref(), Some("feat/x"));
        assert!(w[1].locked);
        assert_eq!(w[2].label(), "detached 0123456");
        assert!(w[2].prunable);
    }

    #[test]
    fn worktree_path() {
        assert_eq!(
            default_worktree_path(Path::new("/src/app"), "feat/x"),
            PathBuf::from("/src/app.worktrees/feat-x")
        );
    }

    #[test]
    fn real_git_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("demo-日本\n ");
        std::fs::create_dir(&repo).unwrap();
        let run = |args: &[&str]| {
            assert!(
                Command::new("git")
                    .arg("-C")
                    .arg(&repo)
                    .args(args)
                    .output()
                    .unwrap()
                    .status
                    .success()
            )
        };
        run(&["init", "-q", "-b", "main"]);
        run(&[
            "-c",
            "user.email=t@t",
            "-c",
            "user.name=t",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "init",
        ]);
        for invalid in ["", "../escape", "/absolute", "-option", ".", "@{-1}"] {
            assert!(
                add_worktree(&repo, invalid).is_err(),
                "accepted {invalid:?}"
            );
        }
        let wt = add_worktree(&repo, "feat/a").unwrap();
        let list = worktrees(&repo);
        assert_eq!(list.len(), 2);
        assert_eq!(list[1].branch.as_deref(), Some("feat/a"));
        assert_eq!(discover_repos(dir.path()), vec![repo.clone()]);
        let canon = repo.canonicalize().unwrap();
        assert_eq!(toplevel(&repo).unwrap().canonicalize().unwrap(), canon);
        assert_eq!(main_repo(&wt).unwrap().canonicalize().unwrap(), canon);
        assert_eq!(
            main_repo(repo.join(".git").parent().unwrap())
                .unwrap()
                .canonicalize()
                .unwrap(),
            canon
        );
        assert!(main_repo(dir.path()).is_none());
        assert_eq!(Client::default().uncommitted(&wt).unwrap(), 0);
        std::fs::write(wt.join("new.txt"), "x").unwrap();
        assert_eq!(Client::default().uncommitted(&wt).unwrap(), 1);
        // Nothing here ever removes a worktree: it stays listed.
        assert_eq!(worktrees(&repo).len(), 2);
    }
}
