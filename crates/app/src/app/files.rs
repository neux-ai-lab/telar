//! The Files panel: changed paths from Git and lazily listed directories.
//! Every scan runs on the background executor, and the rows the panel draws are
//! built once per change, never per frame: the sidebar redraws on every
//! terminal byte, so per-frame work here is paid hundreds of times a second.
use std::collections::HashSet;
use std::ffi::OsString;
use std::rc::Rc;

use gpui::UniformListScrollHandle;
use telarterm_workspace::git::FileStatus;

use super::*;

/// Changed paths are re-read no more often than this while the panel is open.
const CHANGES_REFRESH: Duration = Duration::from_secs(10);
/// Entries listed per directory: the sidebar is not a file manager.
const MAX_ENTRIES: usize = 2_000;
/// Rows the panel holds at most, so a huge checkout cannot stall a frame.
const MAX_ROWS: usize = 2_000;

/// One row of a listed directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirEntry {
    pub path: PathBuf,
    pub dir: bool,
    /// Excluded by `.gitignore` and friends: listed last and dimmed.
    pub ignored: bool,
}

impl DirEntry {
    pub fn name(&self) -> String {
        self.path
            .file_name()
            .unwrap_or(self.path.as_os_str())
            .to_string_lossy()
            .into_owned()
    }
}

/// A row of the panel, resolved ahead of the frame that draws it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileRow {
    /// Heading with an optional right-hand count.
    Section {
        title: &'static str,
        badge: Option<String>,
    },
    /// Folder of a group of changed paths.
    Folder(String),
    /// Empty state or scan failure.
    Note { text: String, warn: bool },
    /// A file, with everything the row needs to draw and to open it.
    File {
        path: PathBuf,
        name: String,
        depth: usize,
        letter: Option<char>,
        /// A folder of the tree, and whether it is open.
        folder: Option<bool>,
        ignored: bool,
    },
}

pub struct FilesState {
    /// The sidebar shows files instead of terminals.
    pub open: bool,
    /// Working copy of the active terminal, from `git rev-parse --show-toplevel`.
    pub root: Option<PathBuf>,
    /// Changed paths of `root`, relative to it and in Git's order.
    pub changed: Vec<FileStatus>,
    /// Folders the user opened, as absolute paths.
    pub expanded: HashSet<PathBuf>,
    /// Listing per directory; absent while it loads.
    pub dirs: HashMap<PathBuf, Vec<DirEntry>>,
    /// Row the user picked, highlighted until another is picked.
    pub selected: Option<PathBuf>,
    /// Last scan failure, shown instead of an empty panel.
    pub error: Option<String>,
    /// What the panel draws, rebuilt only when the state behind it changes.
    pub rows: Rc<Vec<FileRow>>,
    pub scroll: UniformListScrollHandle,
    /// Git's letter per changed path, relative to `root`.
    letters: HashMap<PathBuf, char>,
    refresh: Option<Task<()>>,
    listing: HashSet<PathBuf>,
    last_refresh: Option<std::time::Instant>,
}

impl Default for FilesState {
    fn default() -> Self {
        Self {
            open: false,
            root: None,
            changed: Vec::new(),
            expanded: HashSet::new(),
            dirs: HashMap::new(),
            selected: None,
            error: None,
            rows: Rc::new(Vec::new()),
            scroll: UniformListScrollHandle::new(),
            letters: HashMap::new(),
            refresh: None,
            listing: HashSet::new(),
            last_refresh: None,
        }
    }
}

impl FilesState {
    /// Git's letter for a path of the working copy, if it changed.
    pub fn change_letter(&self, path: &Path) -> Option<char> {
        let root = self.root.as_ref()?;
        self.letters.get(path.strip_prefix(root).ok()?).copied()
    }

    /// Rebuilds the panel's rows: the changed paths grouped by folder, then the
    /// tree of the working copy. Called when a scan, a listing or a folder
    /// changes, never from the render pass.
    pub fn rebuild_rows(&mut self) {
        self.letters = self
            .changed
            .iter()
            .map(|file| (file.path.clone(), file.letter()))
            .collect();
        let mut rows = vec![FileRow::Section {
            title: "Changed",
            badge: Some(match self.changed.len() {
                0 => "clean".to_string(),
                count => count.to_string(),
            }),
        }];
        if let Some(error) = self.error.clone() {
            rows.push(FileRow::Note {
                text: error,
                warn: true,
            });
        } else if self.changed.is_empty() {
            rows.push(FileRow::Note {
                text: match self.root {
                    Some(_) => "No uncommitted changes".to_string(),
                    None => "The focused terminal is not in a Git repository".to_string(),
                },
                warn: false,
            });
        }
        for (folder, indexes) in group_changes(&self.changed) {
            let depth = usize::from(!folder.is_empty());
            if depth == 1 {
                rows.push(FileRow::Folder(folder));
            }
            for i in indexes {
                let Some(file) = self.changed.get(i) else {
                    continue;
                };
                let Some(root) = self.root.as_ref() else {
                    continue;
                };
                rows.push(FileRow::File {
                    path: root.join(&file.path),
                    name: file
                        .path
                        .file_name()
                        .unwrap_or(file.path.as_os_str())
                        .to_string_lossy()
                        .into_owned(),
                    depth,
                    letter: Some(file.letter()),
                    folder: None,
                    ignored: false,
                });
            }
        }
        if let Some(root) = self.root.clone() {
            rows.push(FileRow::Section {
                title: "Files",
                badge: None,
            });
            if self.dirs.contains_key(&root) {
                self.tree_rows(&root, 0, &mut rows);
            } else {
                rows.push(FileRow::Note {
                    text: "Reading…".to_string(),
                    warn: false,
                });
            }
        }
        self.rows = Rc::new(rows);
    }

    /// Appends one directory level, recursing into the folders the user opened.
    fn tree_rows(&self, dir: &Path, depth: usize, rows: &mut Vec<FileRow>) {
        let Some(entries) = self.dirs.get(dir) else {
            return;
        };
        for entry in entries {
            if rows.len() >= MAX_ROWS {
                return;
            }
            let open = entry.dir && self.expanded.contains(&entry.path);
            rows.push(FileRow::File {
                name: entry.name(),
                path: entry.path.clone(),
                depth,
                letter: self.change_letter(&entry.path),
                folder: entry.dir.then_some(open),
                ignored: entry.ignored,
            });
            if open {
                self.tree_rows(&entry.path, depth + 1, rows);
            }
        }
    }
}

/// Changed paths grouped by their folder, both in Git's order: the folder of the
/// first change comes first, and `""` is the working copy's own top level.
pub fn group_changes(changed: &[FileStatus]) -> Vec<(String, Vec<usize>)> {
    let mut groups: Vec<(String, Vec<usize>)> = vec![];
    let mut seen: HashMap<String, usize> = HashMap::new();
    for (i, file) in changed.iter().enumerate() {
        let folder = file
            .path
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        match seen.get(&folder) {
            Some(group) => groups[*group].1.push(i),
            None => {
                seen.insert(folder.clone(), groups.len());
                groups.push((folder, vec![i]));
            }
        }
    }
    groups
}

/// One directory level: what `ignore` keeps first, then the rest marked ignored.
/// Directories sort before files, `.git` is never listed.
fn read_dir(dir: &Path) -> Vec<DirEntry> {
    let kept: HashSet<OsString> = ignore::WalkBuilder::new(dir)
        .max_depth(Some(1))
        .hidden(false)
        .follow_links(false)
        .build()
        .flatten()
        .skip(1)
        .take(MAX_ENTRIES)
        .map(|e| e.file_name().to_os_string())
        .collect();
    let mut out: Vec<DirEntry> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .take(MAX_ENTRIES)
        .filter(|entry| entry.file_name() != *".git")
        .map(|entry| DirEntry {
            dir: entry.file_type().is_ok_and(|t| t.is_dir()),
            ignored: !kept.contains(&entry.file_name()),
            path: entry.path(),
        })
        .collect();
    out.sort_by_cached_key(|e| (e.ignored, !e.dir, e.name().to_lowercase(), e.path.clone()));
    out
}

impl Telar {
    /// Switches the sidebar between terminals and files.
    pub(crate) fn show_files(&mut self, open: bool, cx: &mut Context<Self>) {
        self.files.open = open;
        if open {
            self.refresh_changes(true, cx);
        }
        cx.notify();
    }

    /// Re-reads the focused terminal's working copy and its changed paths.
    /// One scan at a time; `force` ignores the refresh interval.
    pub(crate) fn refresh_changes(&mut self, force: bool, cx: &mut Context<Self>) {
        let Some(cwd) = self
            .active_ws()
            .and_then(|ws| ws.active_terminal())
            .and_then(|id| self.terms.get(&id))
            .map(|e| e.cwd.clone())
        else {
            if self.files.root.take().is_some() {
                self.files.changed.clear();
                self.files.rebuild_rows();
            }
            return;
        };
        if self.files.refresh.is_some() {
            return;
        }
        let due = self
            .files
            .last_refresh
            .is_none_or(|at| at.elapsed() > CHANGES_REFRESH);
        if !due && !force {
            return;
        }
        self.files.last_refresh = Some(std::time::Instant::now());
        let git = self.git.clone();
        // Reuse the working copy when the terminal is still inside it: one Git
        // process per refresh instead of two.
        let known = self.files.root.clone().filter(|root| cwd.starts_with(root));
        self.files.refresh = Some(cx.spawn(async move |this, cx| {
            let scanned = cx
                .background_executor()
                .spawn(async move {
                    let root = match known {
                        Some(root) => root,
                        None => git.toplevel(&cwd)?,
                    };
                    Some((root.clone(), git.status(&root)))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.files.refresh = None;
                match scanned {
                    Some((root, Ok(changed))) => {
                        if this.files.root.as_ref() != Some(&root) {
                            this.files.dirs.clear();
                            this.files.expanded.clear();
                        }
                        this.files.root = Some(root.clone());
                        this.files.changed = changed;
                        this.files.error = None;
                        this.list_dir(root, cx);
                    }
                    Some((root, Err(err))) => {
                        this.files.root = Some(root);
                        this.files.changed.clear();
                        this.files.error = Some(format!("git status failed: {err}"));
                    }
                    None => {
                        this.files.root = None;
                        this.files.changed.clear();
                        this.files.error = None;
                    }
                }
                this.files.rebuild_rows();
                cx.notify();
            });
        }));
    }

    /// Opens or closes a folder of the tree, listing it on first open.
    pub(crate) fn toggle_folder(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        if !self.files.expanded.remove(&dir) {
            self.files.expanded.insert(dir.clone());
            self.list_dir(dir, cx);
        }
        self.files.rebuild_rows();
        cx.notify();
    }

    /// Reads one directory level in the background, unless it is already known
    /// or being read.
    pub(crate) fn list_dir(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        if self.files.dirs.contains_key(&dir) || !self.files.listing.insert(dir.clone()) {
            return;
        }
        cx.spawn(async move |this, cx| {
            let target = dir.clone();
            let entries = cx
                .background_executor()
                .spawn(async move { read_dir(&target) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.files.listing.remove(&dir);
                this.files.dirs.insert(dir, entries);
                this.files.rebuild_rows();
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(path: &str) -> FileStatus {
        FileStatus {
            path: PathBuf::from(path),
            index: ' ',
            worktree: 'M',
            original: None,
        }
    }

    #[test]
    fn changes_group_by_folder_in_git_order() {
        let changed = [
            status("src/app.rs"),
            status("README.md"),
            status("src/ui/tree.rs"),
            status("src/main.rs"),
        ];
        let groups = group_changes(&changed);
        assert_eq!(groups[0], ("src".to_string(), vec![0, 3]));
        assert_eq!(groups[1], (String::new(), vec![1]));
        assert_eq!(groups[2], ("src/ui".to_string(), vec![2]));
        assert!(group_changes(&[]).is_empty());
    }

    #[test]
    fn directories_sort_first_and_git_is_never_listed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir(root.join(".git")).unwrap();
        std::fs::create_dir(root.join("src")).unwrap();
        std::fs::write(root.join("Cargo.toml"), "").unwrap();
        std::fs::write(root.join(".gitignore"), "target\n").unwrap();
        std::fs::create_dir(root.join("target")).unwrap();
        let names: Vec<String> = read_dir(root).iter().map(DirEntry::name).collect();
        assert_eq!(names, ["src", ".gitignore", "Cargo.toml", "target"]);
        let entries = read_dir(root);
        assert!(entries.iter().find(|e| e.name() == "src").unwrap().dir);
        assert!(
            entries
                .iter()
                .find(|e| e.name() == "target")
                .unwrap()
                .ignored
        );
        assert!(!entries.iter().any(|e| e.name() == ".git"));
    }

    #[test]
    fn rows_list_changes_then_the_tree_and_only_open_folders() {
        let root = PathBuf::from("/repo");
        let mut state = FilesState {
            root: Some(root.clone()),
            changed: vec![status("src/app.rs"), status("README.md")],
            ..Default::default()
        };
        state.dirs.insert(
            root.clone(),
            vec![
                DirEntry {
                    path: root.join("src"),
                    dir: true,
                    ignored: false,
                },
                DirEntry {
                    path: root.join("README.md"),
                    dir: false,
                    ignored: false,
                },
            ],
        );
        state.dirs.insert(
            root.join("src"),
            vec![DirEntry {
                path: root.join("src/app.rs"),
                dir: false,
                ignored: false,
            }],
        );
        state.rebuild_rows();
        let names: Vec<String> = state
            .rows
            .iter()
            .map(|row| match row {
                FileRow::Section { title, .. } => format!("# {title}"),
                FileRow::Folder(folder) => format!("/ {folder}"),
                FileRow::Note { text, .. } => format!("? {text}"),
                FileRow::File { name, depth, .. } => format!("{depth} {name}"),
            })
            .collect();
        assert_eq!(
            names,
            [
                "# Changed",
                "/ src",
                "1 app.rs",
                "0 README.md",
                "# Files",
                "0 src",
                "0 README.md",
            ]
        );
        // A changed file of the tree carries Git's letter; an unchanged one does not.
        assert_eq!(state.change_letter(&root.join("src/app.rs")), Some('M'));
        assert_eq!(state.change_letter(&root.join("Cargo.toml")), None);

        state.expanded.insert(root.join("src"));
        state.rebuild_rows();
        assert!(matches!(
            state.rows.last(),
            Some(FileRow::File { name, .. }) if name == "README.md"
        ));
        assert_eq!(
            state
                .rows
                .iter()
                .filter(
                    |row| matches!(row, FileRow::File { depth: 1, name, .. } if name == "app.rs")
                )
                .count(),
            2,
            "the open folder adds its own row for the file"
        );
    }
}
