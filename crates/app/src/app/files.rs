//! Files of the working copies in use: what Git says changed in each of them,
//! and the tree of the focused terminal's one.
//! Every scan runs on the background executor, and what the panels draw is
//! built once per change, never per frame: the shell redraws on every terminal
//! byte, so per-frame work here is paid hundreds of times a second.
use std::collections::HashSet;
use std::ffi::OsString;
use std::rc::Rc;

use gpui::{Focusable, ScrollStrategy, Subscription, UniformListScrollHandle};
use telarterm_workspace::git::FileStatus;

use super::*;
use crate::input::{InputEvent, TextInput};

/// Working copies are re-read no more often than this while something shows them.
const CHANGES_REFRESH: Duration = Duration::from_secs(10);
/// Working copies read per refresh: each costs two Git processes.
const MAX_CHECKOUTS: usize = 12;
/// Entries listed per directory: the panel is not a file manager.
const MAX_ENTRIES: usize = 2_000;
/// Rows the panel holds at most, so a huge checkout cannot stall a frame.
const MAX_ROWS: usize = 2_000;
/// Open folders listed again per refresh, to pick up files agents create.
const MAX_RELISTED: usize = 64;
/// Files the finder looks through, and results it shows.
const MAX_INDEXED: usize = 20_000;
const MAX_HITS: usize = 200;
/// Folders joined into one row, such as `src/main/java`.
const MAX_JOINED: usize = 8;

/// What the right panel shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PanelTab {
    #[default]
    Agent,
    Files,
}

impl PanelTab {
    const KEY: &'static str = "panel_tab";

    pub fn load(store: &Store) -> Self {
        match store.get(Self::KEY).as_deref() {
            Some("files") => Self::Files,
            _ => Self::Agent,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::Files => "files",
        }
    }
}

/// One row of a listed directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirEntry {
    pub path: PathBuf,
    /// File name; several joined by `/` when each folder only holds the next.
    pub name: String,
    pub dir: bool,
    /// Excluded by `.gitignore` and friends: listed last and dimmed.
    pub ignored: bool,
}

/// A row of the Files panel, resolved ahead of the frame that draws it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileRow {
    /// Empty state or scan failure.
    Note { text: String, warn: bool },
    /// An entry of the tree.
    File {
        path: PathBuf,
        name: String,
        depth: usize,
        letter: Option<char>,
        /// A folder of the tree, and whether it is open.
        folder: Option<bool>,
        ignored: bool,
    },
    /// A file the finder matched, with the folder it is in.
    Hit {
        path: PathBuf,
        name: String,
        folder: String,
        letter: Option<char>,
    },
}

/// A changed path of a working copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangedFile {
    pub path: PathBuf,
    pub name: String,
    pub letter: char,
    /// An untracked folder: Git reports it whole.
    pub dir: bool,
    /// Added and removed lines; none for untracked and binary files.
    pub lines: Option<(usize, usize)>,
}

/// What Git last said about one working copy.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Checkout {
    pub files: Vec<ChangedFile>,
    pub added: usize,
    pub removed: usize,
    pub error: Option<String>,
    /// Git's letter per changed path, relative to the working copy.
    letters: HashMap<PathBuf, char>,
}

impl Checkout {
    fn new(root: &Path, status: Vec<FileStatus>, lines: &HashMap<PathBuf, (usize, usize)>) -> Self {
        let files: Vec<ChangedFile> = status
            .iter()
            .map(|file| ChangedFile {
                path: root.join(&file.path),
                name: file
                    .path
                    .file_name()
                    .unwrap_or(file.path.as_os_str())
                    .to_string_lossy()
                    .into_owned(),
                letter: file.letter(),
                dir: file.path.as_os_str().as_encoded_bytes().ends_with(b"/"),
                lines: lines.get(&file.path).copied(),
            })
            .collect();
        let sum = |side: fn(&(usize, usize)) -> usize| {
            files
                .iter()
                .filter_map(|f| f.lines.as_ref())
                .map(side)
                .sum()
        };
        Self {
            added: sum(|lines| lines.0),
            removed: sum(|lines| lines.1),
            letters: status
                .into_iter()
                .map(|file| (file.path.clone(), file.letter()))
                .collect(),
            files,
            error: None,
        }
    }
}

/// The finder over the tree, while it is open.
pub struct Finder {
    pub input: Entity<TextInput>,
    _events: Subscription,
    /// Path relative to the root in lowercase, and the path itself. Absent
    /// while the working copy is being walked.
    index: Option<Rc<Vec<(String, PathBuf)>>>,
}

#[derive(Default)]
pub struct FilesState {
    /// Folder the tree shows: the focused terminal's working copy, or its own
    /// folder outside of Git.
    pub root: Option<PathBuf>,
    /// Changes per working copy in use.
    pub checkouts: HashMap<PathBuf, Checkout>,
    /// Working copies whose changes are unfolded in the sidebar.
    pub unfolded: HashSet<PathBuf>,
    /// Of those, the ones showing every change instead of the first few.
    pub show_all: HashSet<PathBuf>,
    /// Folders the user opened, as absolute paths.
    pub expanded: HashSet<PathBuf>,
    /// Listing per directory; absent while it loads.
    pub dirs: HashMap<PathBuf, Vec<DirEntry>>,
    pub finder: Option<Finder>,
    /// What the panel draws, rebuilt only when the state behind it changes.
    pub rows: Rc<Vec<FileRow>>,
    pub scroll: UniformListScrollHandle,
    /// Folder of the terminal the tree was last read for.
    read_for: Option<PathBuf>,
    refresh: Option<Task<()>>,
    listing: HashSet<PathBuf>,
    last_refresh: Option<std::time::Instant>,
}

impl FilesState {
    /// Git's letter for a path of the shown working copy, if it changed.
    pub fn change_letter(&self, path: &Path) -> Option<char> {
        let root = self.root.as_ref()?;
        let letters = &self.checkouts.get(root)?.letters;
        let path = path.strip_prefix(root).ok()?;
        letters.get(path).copied().or_else(|| {
            // Git reports an untracked folder whole: all inside it is new too.
            path.ancestors()
                .skip(1)
                .any(|dir| letters.get(dir) == Some(&'?'))
                .then_some('?')
        })
    }

    /// Rebuilds the panel's rows. Called when a scan, a listing, a folder or
    /// the search changes, never from the render pass.
    pub fn rebuild_rows(&mut self, query: &str) {
        let note = |text: &str| FileRow::Note {
            text: text.to_string(),
            warn: false,
        };
        let mut rows = Vec::new();
        let query = query.trim().to_lowercase();
        if let Some(finder) = self.finder.as_ref().filter(|_| !query.is_empty()) {
            match (&finder.index, &self.root) {
                (Some(index), Some(root)) => {
                    rows.extend(find(index, &query).into_iter().map(|path| {
                        FileRow::Hit {
                            name: file_name(path),
                            folder: path
                                .parent()
                                .and_then(|dir| dir.strip_prefix(root).ok())
                                .map(|dir| dir.to_string_lossy().into_owned())
                                .unwrap_or_default(),
                            letter: self.change_letter(path),
                            path: path.clone(),
                        }
                    }));
                    if rows.is_empty() {
                        rows.push(note("No files match your search."));
                    }
                }
                _ => rows.push(note("Reading files…")),
            }
        } else if let Some(root) = self.root.clone() {
            if let Some(error) = self.checkouts.get(&root).and_then(|c| c.error.clone()) {
                rows.push(FileRow::Note {
                    text: error,
                    warn: true,
                });
            }
            match self.dirs.get(&root) {
                Some(entries) if entries.is_empty() => rows.push(note("This folder is empty.")),
                Some(_) => self.tree_rows(&root, 0, &mut rows),
                None => rows.push(note("Reading files…")),
            }
        } else {
            rows.push(note("Open a terminal to see its files."));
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
                name: entry.name.clone(),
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

    /// Points the tree at another folder, dropping what belonged to the old one.
    fn set_root(&mut self, root: Option<PathBuf>) -> bool {
        if self.root == root {
            return false;
        }
        self.root = root;
        self.dirs.clear();
        self.expanded.clear();
        self.scroll = UniformListScrollHandle::new();
        true
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// Files whose path has every word of `query`, best first: the name starts
/// with it, then the name has it, then only the folders do.
fn find<'a>(index: &'a [(String, PathBuf)], query: &str) -> Vec<&'a PathBuf> {
    let words: Vec<&str> = query.split_whitespace().collect();
    let Some(first) = words.first() else {
        return Vec::new();
    };
    let mut hits: Vec<((u8, usize), &str, &PathBuf)> = index
        .iter()
        .filter(|(key, _)| words.iter().all(|word| key.contains(word)))
        .map(|(key, path)| {
            let name = key.rsplit('/').next().unwrap_or(key);
            let rank = if name.starts_with(first) {
                0
            } else if name.contains(first) {
                1
            } else {
                2
            };
            ((rank, key.len()), key.as_str(), path)
        })
        .collect();
    hits.sort_unstable_by_key(|(rank, key, _)| (*rank, *key));
    hits.truncate(MAX_HITS);
    hits.into_iter().map(|(_, _, path)| path).collect()
}

/// Every file under `root` that is not ignored, for the finder.
fn index_files(root: &Path) -> Vec<(String, PathBuf)> {
    ignore::WalkBuilder::new(root)
        .hidden(false)
        .follow_links(false)
        .filter_entry(|entry| entry.file_name() != ".git")
        .build()
        .flatten()
        .filter(|entry| entry.file_type().is_some_and(|kind| !kind.is_dir()))
        .take(MAX_INDEXED)
        .map(|entry| {
            let path = entry.into_path();
            let key = path.strip_prefix(root).unwrap_or(&path);
            (key.to_string_lossy().to_lowercase(), path)
        })
        .collect()
}

/// One directory level: what `ignore` keeps first, then the rest marked ignored.
/// Directories sort before files, `.git` is never listed. With `join`, a folder
/// that only holds another folder shares its row.
fn read_dir(dir: &Path, join: bool) -> Vec<DirEntry> {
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
        .map(|entry| {
            let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
            let ignored = !kept.contains(&entry.file_name());
            let path = if join && is_dir && !ignored {
                only_folder_inside(entry.path())
            } else {
                entry.path()
            };
            DirEntry {
                name: path
                    .strip_prefix(dir)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .into_owned(),
                dir: is_dir,
                ignored,
                path,
            }
        })
        .collect();
    out.sort_by_cached_key(|e| (e.ignored, !e.dir, e.name.to_lowercase(), e.path.clone()));
    out
}

/// Follows a folder down while all it holds is one other folder.
fn only_folder_inside(mut dir: PathBuf) -> PathBuf {
    for _ in 0..MAX_JOINED {
        let Ok(mut entries) = std::fs::read_dir(&dir) else {
            break;
        };
        match (entries.next(), entries.next()) {
            (Some(Ok(only)), None) if only.file_type().is_ok_and(|t| t.is_dir()) => {
                dir = only.path();
            }
            _ => break,
        }
    }
    dir
}

/// What one refresh read, applied back on the UI thread.
struct Scan {
    root: Option<PathBuf>,
    checkouts: HashMap<PathBuf, Checkout>,
    dirs: Vec<(PathBuf, Vec<DirEntry>)>,
}

fn read_checkout(git: &git::Client, path: &Path) -> Checkout {
    match git.status(path) {
        Ok(status) if status.is_empty() => Checkout::default(),
        // Before the first commit there is no HEAD to count lines against.
        Ok(status) => Checkout::new(path, status, &git.changed_lines(path).unwrap_or_default()),
        Err(err) => Checkout {
            error: Some(format!("git status failed: {err}")),
            ..Default::default()
        },
    }
}

impl Telar {
    /// Chooses what the right panel shows, and remembers it.
    pub(crate) fn show_panel_tab(&mut self, tab: PanelTab, cx: &mut Context<Self>) {
        if self.panel_tab != tab {
            self.panel_tab = tab;
            if let Err(err) = self.store.set(PanelTab::KEY, tab.as_str()) {
                self.banner = Some((true, format!("Could not save the panel tab: {err}")));
            }
        }
        self.refresh_changes(tab == PanelTab::Files, cx);
        cx.notify();
    }

    /// The tab the right panel shows: only the agent's in simple mode.
    pub(crate) fn shown_panel_tab(&self) -> PanelTab {
        if self.appearance.simple_mode {
            PanelTab::Agent
        } else {
            self.panel_tab
        }
    }

    /// The sidebar lists what changed in each working copy.
    pub(crate) fn lists_changes(&self) -> bool {
        self.appearance.show_changes && !self.appearance.simple_mode
    }

    /// The tree is on screen, so it is worth reading.
    fn files_visible(&self) -> bool {
        self.show_inspector && self.shown_panel_tab() == PanelTab::Files && !self.home_open()
    }

    /// Working copies whose changes the sidebar shows right now.
    fn changes_visible(&self) -> Vec<PathBuf> {
        if !self.lists_changes() || !self.show_sidebar || self.home_open() {
            return Vec::new();
        }
        let mut paths = self
            .active_ws()
            .map(|ws| self.listed_checkouts(ws))
            .unwrap_or_default();
        paths.truncate(MAX_CHECKOUTS);
        paths
    }

    /// Working copy that owns `path`, for diffs and relative names.
    pub(crate) fn checkout_of(&self, path: &Path) -> Option<PathBuf> {
        self.repos
            .values()
            .flatten()
            .map(|worktree| &worktree.path)
            .chain(self.files.root.as_ref())
            .filter(|root| path.starts_with(root))
            .max_by_key(|root| root.as_os_str().len())
            .cloned()
    }

    /// Re-reads the working copies on screen. Nothing runs for a hidden list,
    /// and only one scan runs at a time; `force` ignores the refresh interval.
    pub(crate) fn refresh_changes(&mut self, force: bool, cx: &mut Context<Self>) {
        if self.files.refresh.is_some() {
            return;
        }
        let listed = self.changes_visible();
        let tree = self.files_visible();
        let terminal = self.active_ws().and_then(|ws| ws.active_terminal());
        let cwd = terminal
            .and_then(|id| self.terms.get(&id))
            .map(|entry| entry.cwd.clone())
            .filter(|_| tree);
        if tree && cwd.is_none() {
            self.files.read_for = None;
            if self.files.set_root(None) || self.files.rows.is_empty() {
                self.rebuild_file_rows(cx);
            }
        }
        if listed.is_empty() && cwd.is_none() {
            return;
        }
        let moved = cwd.is_some() && self.files.read_for != cwd;
        let unread = listed
            .iter()
            .any(|path| !self.files.checkouts.contains_key(path));
        let due = self
            .files
            .last_refresh
            .is_none_or(|at| at.elapsed() > CHANGES_REFRESH);
        if !(due || force || moved || unread) {
            return;
        }
        self.files.last_refresh = Some(std::time::Instant::now());
        if cwd.is_some() {
            self.files.read_for.clone_from(&cwd);
        }
        let known = terminal.and_then(|id| self.worktree_path_of(id));
        let git = self.git.clone();
        let old_root = self.files.root.clone();
        let open: Vec<PathBuf> = self
            .files
            .expanded
            .iter()
            .filter(|dir| self.files.dirs.contains_key(*dir))
            .take(MAX_RELISTED)
            .cloned()
            .collect();
        self.files.refresh = Some(cx.spawn(async move |this, cx| {
            let scan = cx
                .background_executor()
                .spawn(async move {
                    let mut paths = listed;
                    let mut root = None;
                    let mut dirs = Vec::new();
                    if let Some(cwd) = cwd {
                        let checkout = known.or_else(|| git.toplevel(&cwd));
                        // Outside of Git nothing below is opened unasked: it
                        // could be a protected folder of the user's home.
                        let join = checkout.is_some();
                        if let Some(checkout) = &checkout
                            && !paths.contains(checkout)
                        {
                            paths.push(checkout.clone());
                        }
                        let shown = checkout.unwrap_or(cwd);
                        dirs.push((shown.clone(), read_dir(&shown, join)));
                        if old_root.as_ref() == Some(&shown) {
                            dirs.extend(open.into_iter().map(|dir| {
                                let entries = read_dir(&dir, join);
                                (dir, entries)
                            }));
                        }
                        root = Some(shown);
                    }
                    let checkouts = paths
                        .into_iter()
                        .map(|path| {
                            let checkout = read_checkout(&git, &path);
                            (path, checkout)
                        })
                        .collect();
                    Scan {
                        root,
                        checkouts,
                        dirs,
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| this.apply_file_scan(scan, cx));
        }));
    }

    fn apply_file_scan(&mut self, scan: Scan, cx: &mut Context<Self>) {
        self.files.refresh = None;
        // The file being read next to its agent follows what the agent writes.
        let viewed = self.viewed_file().map(Path::to_path_buf);
        let lines_of = |checkouts: &HashMap<PathBuf, Checkout>| {
            let viewed = viewed.as_ref()?;
            checkouts
                .values()
                .flat_map(|checkout| checkout.files.iter())
                .find(|file| &file.path == viewed)
                .map(|file| (file.letter, file.lines))
        };
        let changed = lines_of(&self.files.checkouts) != lines_of(&scan.checkouts);
        self.files.checkouts = scan.checkouts;
        if changed {
            self.reload_viewed_file(cx);
        }
        if let Some(root) = scan.root {
            let moved = self.files.set_root(Some(root));
            self.files.dirs.extend(scan.dirs);
            if moved {
                self.index_finder(cx);
            }
            self.rebuild_file_rows(cx);
        }
        cx.notify();
    }

    pub(crate) fn rebuild_file_rows(&mut self, cx: &gpui::App) {
        let query = self
            .files
            .finder
            .as_ref()
            .map(|finder| finder.input.read(cx).text().to_owned())
            .unwrap_or_default();
        self.files.rebuild_rows(&query);
    }

    /// Opens or closes a folder of the tree, listing it on first open.
    pub(crate) fn toggle_folder(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        if !self.files.expanded.remove(&dir) {
            self.files.expanded.insert(dir.clone());
            self.list_dir(dir, cx);
        }
        self.rebuild_file_rows(cx);
        cx.notify();
    }

    /// Reads one directory level in the background, unless it is already known
    /// or being read.
    fn list_dir(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        if self.files.dirs.contains_key(&dir) || !self.files.listing.insert(dir.clone()) {
            return;
        }
        let join = self
            .files
            .root
            .as_ref()
            .is_some_and(|root| self.files.checkouts.contains_key(root));
        cx.spawn(async move |this, cx| {
            let target = dir.clone();
            let entries = cx
                .background_executor()
                .spawn(async move { read_dir(&target, join) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.files.listing.remove(&dir);
                this.files.dirs.insert(dir, entries);
                this.rebuild_file_rows(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Folds or unfolds the changes of a working copy in the sidebar.
    pub(crate) fn toggle_changes(&mut self, checkout: PathBuf, cx: &mut Context<Self>) {
        if !self.files.unfolded.remove(&checkout) {
            self.files.unfolded.insert(checkout);
        } else {
            self.files.show_all.remove(&checkout);
        }
        cx.notify();
    }

    pub(crate) fn show_all_changes(&mut self, checkout: PathBuf, cx: &mut Context<Self>) {
        self.files.show_all.insert(checkout);
        cx.notify();
    }

    /// "Changed files in sidebar" of Settings.
    pub(crate) fn toggle_show_changes(&mut self, cx: &mut Context<Self>) {
        let mut prefs = self.appearance.clone();
        prefs.show_changes = !prefs.show_changes;
        if self.save_appearance(prefs, cx) {
            self.refresh_changes(true, cx);
        }
    }

    /// Opens the search over the tree, or closes it and brings the tree back.
    pub(crate) fn toggle_finder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.files.finder.take().is_some() {
            self.focus_active_pane(window, cx);
        } else {
            let input = cx.new(|cx| TextInput::new("Find a file", "", cx));
            let events =
                cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
                    match event {
                        InputEvent::Changed => {
                            this.files.scroll.scroll_to_item(0, ScrollStrategy::Top);
                            this.rebuild_file_rows(cx);
                            cx.notify();
                        }
                        InputEvent::Submit(_) => {
                            if let Some(FileRow::Hit { path, .. }) = this.files.rows.first() {
                                this.open_file(path.clone(), cx);
                            }
                        }
                        InputEvent::Cancel => this.toggle_finder(window, cx),
                        InputEvent::PasteRequest => {}
                    }
                });
            window.focus(&input.focus_handle(cx));
            self.files.finder = Some(Finder {
                input,
                _events: events,
                index: None,
            });
            self.index_finder(cx);
        }
        self.rebuild_file_rows(cx);
        cx.notify();
    }

    /// Walks the working copy for the finder, when it is open.
    fn index_finder(&mut self, cx: &mut Context<Self>) {
        let (Some(finder), Some(root)) = (self.files.finder.as_mut(), self.files.root.clone())
        else {
            return;
        };
        finder.index = None;
        cx.spawn(async move |this, cx| {
            let target = root.clone();
            let index = cx
                .background_executor()
                .spawn(async move { index_files(&target) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.files.root.as_ref() != Some(&root) {
                    return;
                }
                if let Some(finder) = this.files.finder.as_mut() {
                    finder.index = Some(Rc::new(index));
                    this.rebuild_file_rows(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(path: &str, index: char, worktree: char) -> FileStatus {
        FileStatus {
            path: PathBuf::from(path),
            index,
            worktree,
            original: None,
        }
    }

    fn entry(root: &Path, name: &str, dir: bool) -> DirEntry {
        DirEntry {
            path: root.join(name),
            name: name.to_string(),
            dir,
            ignored: false,
        }
    }

    fn names(state: &FilesState) -> Vec<String> {
        state
            .rows
            .iter()
            .map(|row| match row {
                FileRow::Note { text, .. } => format!("? {text}"),
                FileRow::File { name, depth, .. } => format!("{depth} {name}"),
                FileRow::Hit { name, folder, .. } => format!("= {name} in {folder}"),
            })
            .collect()
    }

    #[test]
    fn a_checkout_adds_up_its_lines_and_knows_untracked_folders() {
        let root = Path::new("/repo");
        let lines = HashMap::from([
            (PathBuf::from("src/app.rs"), (12, 3)),
            (PathBuf::from("README.md"), (1, 0)),
        ]);
        let checkout = Checkout::new(
            root,
            vec![
                status("src/app.rs", ' ', 'M'),
                status("README.md", 'M', ' '),
                status("notes/", '?', '?'),
            ],
            &lines,
        );
        assert_eq!((checkout.added, checkout.removed), (13, 3));
        assert_eq!(checkout.files[0].name, "app.rs");
        assert_eq!(checkout.files[0].path, root.join("src/app.rs"));
        assert!(!checkout.files[0].dir);
        assert!(checkout.files[2].dir && checkout.files[2].lines.is_none());
        assert_eq!(checkout.files[2].name, "notes");
        // The tree looks folders up without Git's trailing slash.
        assert_eq!(checkout.letters.get(Path::new("notes")), Some(&'?'));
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
        let entries = read_dir(root, true);
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["src", ".gitignore", "Cargo.toml", "target"]);
        assert!(entries[0].dir && !entries[0].ignored);
        assert!(entries[3].ignored);
    }

    #[test]
    fn folders_holding_one_folder_share_a_row() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("src/main/java")).unwrap();
        std::fs::write(root.join("src/main/java/A.java"), "").unwrap();
        let joined = read_dir(root, true);
        assert_eq!(joined[0].name, "src/main/java");
        assert_eq!(joined[0].path, root.join("src/main/java"));
        assert_eq!(read_dir(root, false)[0].name, "src");
    }

    #[test]
    fn rows_are_the_tree_with_only_open_folders() {
        let root = PathBuf::from("/repo");
        let mut state = FilesState {
            root: Some(root.clone()),
            ..Default::default()
        };
        state.rebuild_rows("");
        assert_eq!(names(&state), ["? Reading files…"]);

        state.checkouts.insert(
            root.clone(),
            Checkout::new(&root, vec![status("src/app.rs", ' ', 'M')], &HashMap::new()),
        );
        state.dirs.insert(
            root.clone(),
            vec![entry(&root, "src", true), entry(&root, "README.md", false)],
        );
        let src = root.join("src");
        state
            .dirs
            .insert(src.clone(), vec![entry(&src, "app.rs", false)]);
        state.rebuild_rows("");
        assert_eq!(names(&state), ["0 src", "0 README.md"]);

        state.expanded.insert(src.clone());
        state.rebuild_rows("");
        assert_eq!(names(&state), ["0 src", "1 app.rs", "0 README.md"]);
        assert_eq!(state.change_letter(&src.join("app.rs")), Some('M'));
        assert_eq!(state.change_letter(&root.join("README.md")), None);

        assert!(state.set_root(Some(PathBuf::from("/other"))));
        assert!(state.dirs.is_empty() && state.expanded.is_empty());
    }

    #[test]
    fn the_finder_prefers_names_over_folders() {
        let index: Vec<(String, PathBuf)> = [
            "theme/readme.md",
            "docs/my-theme.md",
            "src/theme.rs",
            "src/app.rs",
        ]
        .map(|path| (path.to_string(), PathBuf::from(path)))
        .into();
        let hits = |query| -> Vec<&str> {
            find(&index, query)
                .into_iter()
                .filter_map(|path| path.to_str())
                .collect()
        };
        assert_eq!(
            hits("theme"),
            ["src/theme.rs", "docs/my-theme.md", "theme/readme.md"]
        );
        assert_eq!(hits("app src"), ["src/app.rs"]);
        assert!(hits("nope").is_empty() && hits("").is_empty());
    }

    #[test]
    fn the_finder_skips_ignored_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir(root.join(".git")).unwrap();
        std::fs::create_dir(root.join("target")).unwrap();
        std::fs::write(root.join(".gitignore"), "target\n").unwrap();
        std::fs::write(root.join("target/out.rs"), "").unwrap();
        std::fs::write(root.join("Main.rs"), "").unwrap();
        let mut keys: Vec<String> = index_files(root).into_iter().map(|(key, _)| key).collect();
        keys.sort();
        assert_eq!(keys, [".gitignore", "main.rs"]);
    }
}
