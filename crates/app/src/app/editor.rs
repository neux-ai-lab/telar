//! Opening files in the viewer: reading them and their diffs off the UI thread.
//! The state itself and its rules live in `crate::editor`.
use gpui::UniformListScrollHandle;
use telarterm_syntax::Lang;

use crate::editor::{
    Change, Diff, DiffRow, EditorState, MAX_BYTES, MAX_LINES, Mode, OpenFile, Pos, Selection,
    language_of, parse_unified_diff, split_lines, widest, word_at,
};

use super::*;

/// Bytes read to decide whether a file is binary.
const SNIFF: usize = 8 * 1024;

/// Reads one file for the viewer, with the limits that keep a huge or binary
/// file from reaching the UI. Runs on the background executor.
fn read_file(path: PathBuf) -> OpenFile {
    let notice = |text: String| OpenFile {
        notice: Some(text),
        loading: false,
        ..OpenFile::loading(path.clone())
    };
    let size = match std::fs::metadata(&path) {
        Ok(meta) if meta.is_dir() => return notice("This is a folder.".to_string()),
        Ok(meta) => meta.len(),
        Err(err) => return notice(format!("Could not read this file: {err}")),
    };
    if size > MAX_BYTES {
        return notice(format!(
            "This file is {} MB; the viewer shows files up to {} MB.",
            size / 1_000_000,
            MAX_BYTES / 1_000_000
        ));
    }
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(err) => return notice(format!("Could not read this file: {err}")),
    };
    if bytes.iter().take(SNIFF).any(|byte| *byte == 0) {
        return notice("This looks like a binary file.".to_string());
    }
    let lossy = std::str::from_utf8(&bytes).is_err();
    let text = String::from_utf8_lossy(&bytes);
    let mut lines = split_lines(&text, Lang::of_path(&path));
    let truncated = lines.len() > MAX_LINES;
    lines.truncate(MAX_LINES);
    OpenFile {
        widest: widest(lines.iter().map(|line| &line.text)),
        language: language_of(&path),
        path,
        lines,
        notice: None,
        lossy,
        truncated,
        mode: Mode::File,
        diff: None,
        diffing: false,
        cursor: 0,
        selection: None,
        loading: false,
    }
}

/// Reads what Git has to say about one file. An untracked file has no diff to
/// read, so its own content stands in as one long addition.
fn read_diff(git: &git::Client, root: PathBuf, path: PathBuf) -> Diff {
    let lang = Lang::of_path(&path);
    match git.diff_file(&root, &path) {
        Ok(Some(out)) => parse_unified_diff(&out, lang),
        Ok(None) => {
            let file = read_file(path);
            if let Some(notice) = file.notice {
                return Diff {
                    notice: Some(notice),
                    ..Default::default()
                };
            }
            let added = file.lines.len();
            Diff {
                rows: file
                    .lines
                    .into_iter()
                    .enumerate()
                    .map(|(i, line)| DiffRow::Line {
                        old: None,
                        new: Some(i),
                        change: Change::Added,
                        line,
                    })
                    .collect(),
                added,
                removed: 0,
                notice: Some("Untracked: none of this file is committed yet.".to_string()),
                widest: file.widest,
            }
        }
        Err(err) => Diff {
            notice: Some(format!("git diff failed: {err}")),
            ..Default::default()
        },
    }
}

/// Scroll position of the code view, one per viewer rather than per file: the
/// list is rebuilt when the active file or its mode changes.
#[derive(Default)]
pub struct EditorUi {
    pub state: EditorState,
    pub scroll: Option<UniformListScrollHandle>,
    /// The file takes the place of the terminals instead of sitting beside them.
    pub full: bool,
    /// Where the pointer is while it drags a selection.
    pub drag: Option<gpui::Point<gpui::Pixels>>,
    /// Scrolls while a drag is held above or below the code.
    drag_scroll: Option<gpui::Task<()>>,
}

impl EditorUi {
    pub fn scroll(&mut self) -> UniformListScrollHandle {
        self.scroll
            .get_or_insert_with(UniformListScrollHandle::new)
            .clone()
    }
}

impl Telar {
    /// The viewer is on screen, beside the terminals.
    pub(crate) fn editor_open(&self) -> bool {
        self.editor.state.open && !self.editor.state.files.is_empty() && !self.appearance.focus_mode
    }

    /// The viewer covers the terminals and the composer.
    pub(crate) fn editor_full(&self) -> bool {
        self.editor.full && self.editor_open()
    }

    /// Gives the file the whole middle of the window, or the terminals back.
    pub(crate) fn toggle_full_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.state.files.is_empty() || self.appearance.focus_mode {
            return;
        }
        self.editor.full = !self.editor_full();
        self.editor.state.open = true;
        self.focus_active_pane(window, cx);
        cx.notify();
    }

    /// File the user is reading, which the lists highlight.
    pub(crate) fn viewed_file(&self) -> Option<&Path> {
        let file = self.editor.state.active_file();
        file.filter(|_| self.editor_open())
            .map(|file| file.path.as_path())
    }

    /// Opens a file in the viewer. One that was already open is read again:
    /// an agent may have changed it since.
    pub(crate) fn open_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.appearance.focus_mode {
            return;
        }
        self.editor.state.open(path);
        self.editor.scroll = None;
        self.reload_viewed_file(cx);
        cx.notify();
    }

    /// Opens a changed path on what changed in it. An untracked folder has no
    /// diff of its own, so the tree shows it instead.
    pub(crate) fn open_change(&mut self, path: PathBuf, dir: bool, cx: &mut Context<Self>) {
        if dir {
            self.set_inspector(true, cx);
            self.show_panel_tab(files::PanelTab::Files, cx);
            // Without the slash Git adds, as the tree knows it.
            let path: PathBuf = path.components().collect();
            if !self.files.expanded.contains(&path) {
                self.toggle_folder(path, cx);
            }
            return;
        }
        self.open_file(path, cx);
        self.set_file_mode(Mode::Diff, cx);
    }

    /// Reads the file in front again, and its diff if that is what is shown.
    /// What is on screen stays until the new content arrives.
    pub(crate) fn reload_viewed_file(&mut self, cx: &mut Context<Self>) {
        let Some(file) = self.editor.state.active_file() else {
            return;
        };
        let (path, mode) = (file.path.clone(), file.mode);
        cx.spawn(async move |this, cx| {
            let file = cx
                .background_executor()
                .spawn(async move { read_file(path) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.editor.state.loaded(file);
                cx.notify();
            });
        })
        .detach();
        if mode == Mode::Diff {
            self.read_viewed_diff(cx);
        }
    }

    /// Shows the file as it is on disk, or what Git sees changed in it.
    pub(crate) fn set_file_mode(&mut self, mode: Mode, cx: &mut Context<Self>) {
        let Some(file) = self.editor.state.active_file_mut() else {
            return;
        };
        if file.mode == mode {
            return;
        }
        file.mode = mode;
        file.selection = None;
        self.editor.scroll = None;
        if mode == Mode::Diff {
            self.read_viewed_diff(cx);
        }
        cx.notify();
    }

    fn read_viewed_diff(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self
            .editor
            .state
            .active_file()
            .filter(|file| !file.diffing)
            .map(|file| file.path.clone())
        else {
            return;
        };
        let Some(root) = self.checkout_of(&path) else {
            return;
        };
        if let Some(file) = self.editor.state.active_file_mut() {
            file.diffing = true;
        }
        let git = self.git.clone();
        cx.spawn(async move |this, cx| {
            let target = path.clone();
            let diff = cx
                .background_executor()
                .spawn(async move { read_diff(&git, root, target) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.editor.state.diffed(&path, diff);
                cx.notify();
            });
        })
        .detach();
    }

    /// Closes one file of the viewer; the last one closes the viewer itself.
    pub(crate) fn close_file(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.state.close(index);
        self.editor.scroll = None;
        self.leave_full_if_closed(window, cx);
        cx.notify();
    }

    pub(crate) fn activate_file(&mut self, index: usize, cx: &mut Context<Self>) {
        self.editor.state.activate(index);
        self.editor.scroll = None;
        cx.notify();
    }

    /// Hides or shows the viewer, keeping the open files.
    pub(crate) fn toggle_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.state.files.is_empty() || self.appearance.focus_mode {
            return;
        }
        self.editor.state.open = !self.editor.state.open;
        self.leave_full_if_closed(window, cx);
        cx.notify();
    }

    /// The terminals come back, and the keyboard with them, once a full-size
    /// viewer closes.
    fn leave_full_if_closed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.full && !self.editor_open() {
            self.editor.full = false;
            self.focus_active_pane(window, cx);
        }
    }

    /// A press on the code: puts the cursor there and starts a selection. Two
    /// clicks take the word, three the line, and ⇧ extends what is selected.
    pub(crate) fn press_code(
        &mut self,
        event: &gpui::MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The keyboard follows, so ⌘C reaches the viewer and not a terminal.
        window.focus(&self.focus);
        let Some(pos) = self.code_position(event.position, window) else {
            return;
        };
        let Some(file) = self.editor.state.active_file_mut() else {
            return;
        };
        if file.mode == Mode::File {
            file.cursor = pos.row;
        }
        let text = file.code_at(pos.row).map_or("", |line| line.text.as_str());
        let range = match event.click_count {
            1 => pos.byte..pos.byte,
            2 => word_at(text, pos.byte),
            _ => 0..text.len(),
        };
        let at = |byte| Pos { row: pos.row, byte };
        let anchor = match file.selection {
            Some(selection) if event.modifiers.shift => selection.anchor,
            _ => at(range.start),
        };
        file.selection = Some(Selection {
            anchor,
            head: at(range.end),
        });
        // A small move after a double click must not undo the word it took.
        if event.click_count == 1 {
            self.editor.drag = Some(event.position);
            self.editor.drag_scroll = Some(cx.spawn_in(window, async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(30))
                        .await;
                    let dragging =
                        this.update_in(cx, |this, window, cx| this.scroll_with_drag(window, cx));
                    if !matches!(dragging, Ok(true)) {
                        break;
                    }
                }
            }));
        }
        cx.notify();
    }

    /// Takes the selection to the pointer.
    pub(crate) fn drag_code(
        &mut self,
        position: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editor.drag = Some(position);
        let Some(head) = self.code_position(position, window) else {
            return;
        };
        if let Some(selection) = self
            .editor
            .state
            .active_file_mut()
            .and_then(|file| file.selection.as_mut())
            && selection.head != head
        {
            selection.head = head;
            cx.notify();
        }
    }

    pub(crate) fn release_code(&mut self) {
        self.editor.drag = None;
        self.editor.drag_scroll = None;
    }

    /// Moves the code under a drag held past its top or bottom edge, faster the
    /// further away it is. Returns whether the drag goes on.
    fn scroll_with_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(position) = self.editor.drag else {
            return false;
        };
        let handle = self.editor.scroll().0.borrow().base_handle.clone();
        let bounds = handle.bounds();
        let past = if position.y < bounds.top() {
            position.y - bounds.top()
        } else if position.y > bounds.bottom() {
            position.y - bounds.bottom()
        } else {
            return true;
        };
        let mut offset = handle.offset();
        // The list itself stops at its last row.
        offset.y = (offset.y - past * 0.5).min(gpui::px(0.));
        handle.set_offset(offset);
        self.drag_code(position, window, cx);
        cx.notify();
        true
    }

    /// Copies the selected code. Returns whether there was any.
    pub(crate) fn copy_code(&self, cx: &mut Context<Self>) -> bool {
        let text = self
            .editor
            .state
            .active_file()
            .filter(|_| self.editor_open())
            .and_then(OpenFile::selected_text);
        let Some(text) = text else {
            return false;
        };
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        true
    }

    pub(crate) fn select_all_code(&mut self, cx: &mut Context<Self>) {
        if !self.editor_open() {
            return;
        }
        if let Some(file) = self.editor.state.active_file_mut() {
            file.select_all();
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(file: &OpenFile) -> Vec<&str> {
        file.lines.iter().map(|line| line.text.as_str()).collect()
    }

    #[test]
    fn reads_text_and_refuses_binary_or_oversized_files() {
        let dir = tempfile::tempdir().unwrap();
        let text = dir.path().join("a.rs");
        std::fs::write(&text, "fn main() {}\n").unwrap();
        let file = read_file(text);
        assert_eq!(texts(&file), ["fn main() {}", ""]);
        assert_eq!(file.language, "Rust");
        assert!(file.notice.is_none() && !file.lossy && !file.loading);
        assert!(!file.lines[0].spans.is_empty(), "Rust is painted");

        let binary = dir.path().join("a.bin");
        std::fs::write(&binary, [0u8, 1, 2, 3]).unwrap();
        assert_eq!(
            read_file(binary).notice.as_deref(),
            Some("This looks like a binary file.")
        );

        let missing = read_file(dir.path().join("nope.rs"));
        assert!(missing.notice.is_some() && missing.lines.is_empty());
        assert!(read_file(dir.path().to_path_buf()).notice.is_some());
    }

    #[test]
    fn invalid_utf8_is_shown_but_marked_lossy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        std::fs::write(&path, [b'h', b'i', 0xff, b'!']).unwrap();
        let file = read_file(path);
        assert!(file.lossy, "what is shown is not what is on disk");
        assert_eq!(file.lines.len(), 1);
    }

    /// Needs a real `git`; the rest of the diff path is covered by the parser's
    /// own tests in `crate::editor`.
    #[test]
    fn diffs_a_changed_file_and_treats_an_untracked_one_as_all_new() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let run = |args: &[&str]| {
            std::process::Command::new("git")
                .current_dir(&root)
                .args(args)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_SYSTEM", "/dev/null")
                .output()
                .expect("git runs in tests")
        };
        run(&["init", "-q"]);
        run(&["config", "user.email", "t@t"]);
        run(&["config", "user.name", "t"]);
        std::fs::write(root.join("a.rs"), "one\ntwo\n").unwrap();
        run(&["add", "."]);
        run(&["commit", "-qm", "first"]);
        std::fs::write(root.join("a.rs"), "one\nchanged\n").unwrap();
        std::fs::write(root.join("new.rs"), "fresh\n").unwrap();

        let git = git::Client::default();
        let diff = read_diff(&git, root.clone(), root.join("a.rs"));
        assert_eq!((diff.added, diff.removed), (1, 1));
        assert!(diff.notice.is_none());
        assert!(diff.rows.iter().any(
            |row| matches!(row, DiffRow::Line { line, change: Change::Added, .. }
                    if line.text == "changed")
        ));

        let untracked = read_diff(&git, root.clone(), root.join("new.rs"));
        assert_eq!(untracked.removed, 0);
        assert!(untracked.added >= 1);
        assert!(
            untracked
                .notice
                .as_deref()
                .is_some_and(|n| n.contains("Untracked"))
        );
    }
}
