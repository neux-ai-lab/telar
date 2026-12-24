//! Pure state of the file viewer: which files are open, which one is in front,
//! what each one holds, and how its lines are coloured. No I/O and no GPUI:
//! reading, diffing and drawing live in `app::editor` and `ui::editor`.
use std::ops::Range;
use std::path::{Path, PathBuf};

use telarterm_syntax::{Kind, Lang};

/// Largest file the viewer shows; beyond it, a notice instead of content.
pub const MAX_BYTES: u64 = 4 * 1024 * 1024;
/// Most lines the viewer shows, whatever the file's size.
pub const MAX_LINES: usize = 100_000;
/// Files beyond this length are shown unpainted: highlighting one is a parse of
/// the whole text, and past this size it stops being worth the wait.
pub const MAX_HIGHLIGHT_LINES: usize = 20_000;
/// Files open at once; the oldest inactive one goes when a new file arrives.
pub const MAX_OPEN: usize = 12;

/// How the file is being looked at.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// The file as it is on disk.
    #[default]
    File,
    /// What Git would show as changed in it.
    Diff,
}

/// One line of the file, with the coloured runs inside it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Line {
    pub text: String,
    /// Runs to paint, as byte ranges into `text`: sorted, never overlapping.
    pub spans: Vec<(Range<usize>, Kind)>,
}

impl Line {
    /// The line split into runs covering all of it, painted or not, in order.
    pub fn runs(&self) -> Vec<(&str, Option<Kind>)> {
        let mut out = Vec::with_capacity(self.spans.len() * 2 + 1);
        let mut at = 0;
        for (range, kind) in &self.spans {
            if range.start > at
                && let Some(text) = self.text.get(at..range.start)
            {
                out.push((text, None));
            }
            if let Some(text) = self.text.get(range.clone()) {
                out.push((text, Some(*kind)));
            }
            at = range.end;
        }
        if let Some(text) = self.text.get(at..)
            && !text.is_empty()
        {
            out.push((text, None));
        }
        out
    }
}

/// Which side of a change a diff line sits on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Context,
    Added,
    Removed,
}

/// One row of a unified diff: a hunk header, or a line of one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiffRow {
    /// `@@ -a,b +c,d @@` and whatever Git puts after it.
    Hunk(String),
    Line {
        /// Line number on the old side, absent for added lines.
        old: Option<usize>,
        /// Line number on the new side, absent for removed lines.
        new: Option<usize>,
        change: Change,
        line: Line,
    },
}

/// The diff of one file, once Git has answered.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Diff {
    pub rows: Vec<DiffRow>,
    pub added: usize,
    pub removed: usize,
    /// Why there is no diff to show.
    pub notice: Option<String>,
    /// Row with the longest text: it sets how far the view scrolls sideways.
    pub widest: usize,
}

impl Diff {
    /// Finds the widest row, once the rows are in.
    pub fn measured(mut self) -> Self {
        self.widest = widest(self.rows.iter().map(|row| match row {
            DiffRow::Hunk(header) => header,
            DiffRow::Line { line, .. } => &line.text,
        }));
        self
    }
}

/// Index of the longest text, in characters.
pub fn widest<'a>(texts: impl Iterator<Item = &'a String>) -> usize {
    texts
        .enumerate()
        .max_by_key(|(_, text)| text.chars().count())
        .map_or(0, |(i, _)| i)
}

/// A place in the text on screen: a row of the current mode and a byte in it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pos {
    pub row: usize,
    pub byte: usize,
}

/// Selected text, from where the user started to where the pointer is now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub anchor: Pos,
    pub head: Pos,
}

impl Selection {
    fn ordered(self) -> (Pos, Pos) {
        (self.anchor.min(self.head), self.anchor.max(self.head))
    }

    /// The part of `text`, shown at `row`, that is selected, and whether the
    /// selection goes on past its end.
    pub fn on_row(self, row: usize, text: &str) -> Option<(Range<usize>, bool)> {
        let (from, to) = self.ordered();
        if from == to || row < from.row || row > to.row {
            return None;
        }
        let start = if row == from.row { from.byte } else { 0 };
        let end = if row == to.row { to.byte } else { text.len() };
        let start = floor_boundary(text, start);
        Some((start..floor_boundary(text, end).max(start), row < to.row))
    }
}

/// `byte`, moved back to the nearest place where `text` can be cut.
fn floor_boundary(text: &str, byte: usize) -> usize {
    let mut byte = byte.min(text.len());
    while !text.is_char_boundary(byte) {
        byte -= 1;
    }
    byte
}

/// The word around `byte`, or the single character there if it is not in one.
pub fn word_at(text: &str, byte: usize) -> Range<usize> {
    let byte = floor_boundary(text, byte);
    let in_word = |ch: &char| ch.is_alphanumeric() || *ch == '_';
    let before: usize = text[..byte]
        .chars()
        .rev()
        .take_while(in_word)
        .map(char::len_utf8)
        .sum();
    let after: usize = text[byte..]
        .chars()
        .take_while(in_word)
        .map(char::len_utf8)
        .sum();
    if before + after > 0 {
        return byte - before..byte + after;
    }
    byte..byte + text[byte..].chars().next().map_or(0, char::len_utf8)
}

/// One file in the viewer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenFile {
    pub path: PathBuf,
    /// The file's lines, without their terminators; empty while loading or
    /// when `notice` explains why there is nothing to show.
    pub lines: Vec<Line>,
    /// Human name of the language, for the status bar.
    pub language: &'static str,
    /// Why the content is not shown: too large, binary, unreadable.
    pub notice: Option<String>,
    /// Read with replacement characters, so what is shown is not the file.
    pub lossy: bool,
    /// Truncated at `MAX_LINES`.
    pub truncated: bool,
    pub mode: Mode,
    /// Git's view of the file; read on the first switch to `Mode::Diff`.
    pub diff: Option<Diff>,
    /// A diff is being read.
    pub diffing: bool,
    /// Line the user picked, zero-based, for the status bar.
    pub cursor: usize,
    /// Selected text, in the rows of the current mode.
    pub selection: Option<Selection>,
    /// Still being read in the background.
    pub loading: bool,
    /// Line with the longest text: it sets how far the view scrolls sideways.
    pub widest: usize,
}

impl OpenFile {
    /// A file that is being read; `lines` and `notice` arrive with the content.
    pub fn loading(path: PathBuf) -> Self {
        Self {
            language: language_of(&path),
            path,
            lines: Vec::new(),
            notice: None,
            lossy: false,
            truncated: false,
            mode: Mode::default(),
            diff: None,
            diffing: false,
            cursor: 0,
            selection: None,
            loading: true,
            widest: 0,
        }
    }

    /// Rows on screen in the current mode.
    pub fn row_count(&self) -> usize {
        match self.mode {
            Mode::File => self.lines.len(),
            Mode::Diff => self.diff.as_ref().map_or(0, |diff| diff.rows.len()),
        }
    }

    /// The code at `row` in the current mode; a hunk header has none.
    pub fn code_at(&self, row: usize) -> Option<&Line> {
        match self.mode {
            Mode::File => self.lines.get(row),
            Mode::Diff => match self.diff.as_ref()?.rows.get(row)? {
                DiffRow::Line { line, .. } => Some(line),
                DiffRow::Hunk(_) => None,
            },
        }
    }

    pub fn select_all(&mut self) {
        let Some(row) = self.row_count().checked_sub(1) else {
            return;
        };
        let byte = self.code_at(row).map_or(0, |line| line.text.len());
        self.selection = Some(Selection {
            anchor: Pos::default(),
            head: Pos { row, byte },
        });
    }

    /// The selected code, without line numbers, diff signs or hunk headers.
    pub fn selected_text(&self) -> Option<String> {
        let selection = self.selection?;
        let (from, to) = selection.ordered();
        let rows: Vec<&str> = (from.row..=to.row.min(self.row_count().checked_sub(1)?))
            .filter_map(|row| {
                let text = &self.code_at(row)?.text;
                let (range, _) = selection.on_row(row, text)?;
                Some(&text[range])
            })
            .collect();
        let text = rows.join("\n");
        (!text.is_empty()).then_some(text)
    }

    pub fn name(&self) -> String {
        self.path
            .file_name()
            .unwrap_or(self.path.as_os_str())
            .to_string_lossy()
            .into_owned()
    }
}

/// Splits `text` into lines, painted with `lang`'s grammar when there is one.
/// Spans that run across lines, such as block comments, are clipped per line.
pub fn split_lines(text: &str, lang: Option<Lang>) -> Vec<Line> {
    let mut lines: Vec<(Range<usize>, &str)> = Vec::new();
    let mut start = 0;
    for (at, _) in text.match_indices('\n') {
        let end = if text[..at].ends_with('\r') {
            at - 1
        } else {
            at
        };
        lines.push((start..end, &text[start..end]));
        start = at + 1;
    }
    // Text after the last newline is a line too; so is the empty line a
    // trailing newline leaves behind.
    lines.push((start..text.len(), &text[start..]));
    let spans = match lang.filter(|_| lines.len() <= MAX_HIGHLIGHT_LINES) {
        Some(lang) => telarterm_syntax::highlights(lang, text),
        None => Vec::new(),
    };
    let mut out: Vec<Line> = Vec::with_capacity(lines.len());
    let mut next = 0;
    for (range, line) in lines {
        let mut owned = Line {
            text: line.to_string(),
            spans: Vec::new(),
        };
        // Spans are sorted, so only those reaching into this line can match.
        while let Some(span) = spans.get(next) {
            if span.range.start >= range.end {
                break;
            }
            let from = span.range.start.max(range.start) - range.start;
            let to = (span.range.end.min(range.end)).saturating_sub(range.start);
            if from < to {
                owned.spans.push((from..to, span.kind));
            }
            if span.range.end > range.end {
                // Keeps the rest of a multi-line span for the lines below.
                break;
            }
            next += 1;
        }
        out.push(owned);
    }
    out
}

/// Reads `git diff`'s unified output into rows the viewer can draw.
/// Anything outside a hunk (the `diff --git`, `index` and `---`/`+++` headers)
/// is dropped: the viewer already knows which file this is.
pub fn parse_unified_diff(out: &str, lang: Option<Lang>) -> Diff {
    let mut diff = Diff::default();
    let (mut old, mut new) = (0usize, 0usize);
    let mut in_hunk = false;
    for row in out.lines() {
        if let Some(rest) = row.strip_prefix("@@") {
            let Some((range, _)) = rest.split_once("@@") else {
                continue;
            };
            (old, new) = hunk_starts(range);
            in_hunk = true;
            diff.rows.push(DiffRow::Hunk(row.to_string()));
            continue;
        }
        if !in_hunk {
            continue;
        }
        let (change, text) = match row.split_at_checked(1) {
            Some(("+", text)) => (Change::Added, text),
            Some(("-", text)) => (Change::Removed, text),
            Some((" ", text)) => (Change::Context, text),
            // "\ No newline at end of file", and the blank line Git writes for
            // an empty context line.
            Some(("\\", _)) => continue,
            _ if row.is_empty() => (Change::Context, ""),
            _ => continue,
        };
        let line = split_lines(text, lang).pop().unwrap_or_default();
        let row = match change {
            Change::Added => {
                diff.added += 1;
                new += 1;
                DiffRow::Line {
                    old: None,
                    new: Some(new - 1),
                    change,
                    line,
                }
            }
            Change::Removed => {
                diff.removed += 1;
                old += 1;
                DiffRow::Line {
                    old: Some(old - 1),
                    new: None,
                    change,
                    line,
                }
            }
            Change::Context => {
                old += 1;
                new += 1;
                DiffRow::Line {
                    old: Some(old - 1),
                    new: Some(new - 1),
                    change,
                    line,
                }
            }
        };
        diff.rows.push(row);
    }
    diff.measured()
}

/// First line of each side of a hunk, from ` -a,b +c,d `, counted from zero:
/// Git writes them from one, and every line number the viewer holds is an index.
fn hunk_starts(range: &str) -> (usize, usize) {
    let number = |field: &str| -> usize {
        field
            .trim_start_matches(['-', '+'])
            .split(',')
            .next()
            .and_then(|n| n.parse::<usize>().ok())
            .unwrap_or(1)
            .saturating_sub(1)
    };
    let mut fields = range.split_whitespace();
    let old = fields.next().map(number).unwrap_or(1);
    let new = fields.next().map(number).unwrap_or(1);
    (old, new)
}

/// The viewer's own state: open files and which one is in front.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct EditorState {
    pub files: Vec<OpenFile>,
    /// Index into `files`; meaningless when `files` is empty.
    pub active: usize,
    /// The viewer is shown beside the terminals.
    pub open: bool,
}

impl EditorState {
    pub fn active_file(&self) -> Option<&OpenFile> {
        self.files.get(self.active)
    }

    pub fn active_file_mut(&mut self) -> Option<&mut OpenFile> {
        self.files.get_mut(self.active)
    }

    pub fn index_of(&self, path: &Path) -> Option<usize> {
        self.files.iter().position(|file| file.path == path)
    }

    /// Brings `path` to the front, adding it as loading if it is not open yet.
    /// Returns whether the file still has to be read.
    pub fn open(&mut self, path: PathBuf) -> bool {
        self.open = true;
        if let Some(index) = self.index_of(&path) {
            self.active = index;
            return false;
        }
        if self.files.len() >= MAX_OPEN {
            // Drop the oldest file the user is not looking at.
            if let Some(index) = (0..self.files.len()).find(|i| *i != self.active) {
                self.close(index);
            }
        }
        self.files.push(OpenFile::loading(path));
        self.active = self.files.len() - 1;
        true
    }

    /// Fills in a file that finished loading, if it is still open. What the
    /// user chose about it — the mode, the line and the diff already read —
    /// survives, so a file can be read again while it is on screen.
    pub fn loaded(&mut self, file: OpenFile) {
        if let Some(index) = self.index_of(&file.path) {
            let kept = &self.files[index];
            let (mode, diffing) = (kept.mode, kept.diffing);
            let cursor = kept.cursor.min(file.lines.len().saturating_sub(1));
            // A selection points into the text it was made on.
            let selection = kept
                .selection
                .filter(|_| mode == Mode::Diff || kept.lines == file.lines);
            let diff = self.files[index].diff.take();
            self.files[index] = OpenFile {
                mode,
                diff,
                diffing,
                cursor,
                selection,
                ..file
            };
        }
    }

    /// Stores a diff that finished reading, if its file is still open.
    pub fn diffed(&mut self, path: &Path, diff: Diff) {
        if let Some(index) = self.index_of(path) {
            let file = &mut self.files[index];
            let same = file.diff.as_ref().is_some_and(|old| old.rows == diff.rows);
            if file.mode == Mode::Diff && !same {
                file.selection = None;
            }
            file.diff = Some(diff);
            file.diffing = false;
        }
    }

    pub fn close(&mut self, index: usize) {
        if index >= self.files.len() {
            return;
        }
        self.files.remove(index);
        self.active = self
            .active
            .saturating_sub(usize::from(index <= self.active));
        self.active = self.active.min(self.files.len().saturating_sub(1));
        if self.files.is_empty() {
            self.open = false;
        }
    }

    pub fn activate(&mut self, index: usize) {
        if index < self.files.len() {
            self.active = index;
            self.open = true;
        }
    }
}

/// Language name from the path's extension, for the status bar.
pub fn language_of(path: &Path) -> &'static str {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let extension = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    match (name.as_str(), extension.as_str()) {
        ("dockerfile", _) => "Dockerfile",
        ("makefile", _) => "Makefile",
        (_, "rs") => "Rust",
        (_, "ts" | "tsx" | "mts" | "cts") => "TypeScript",
        (_, "js" | "jsx" | "mjs" | "cjs") => "JavaScript",
        (_, "py" | "pyi") => "Python",
        (_, "json" | "jsonc") => "JSON",
        (_, "md" | "markdown") => "Markdown",
        ("cargo.lock" | "poetry.lock" | "uv.lock", _) | (_, "toml") => "TOML",
        (_, "yaml" | "yml") => "YAML",
        (_, "sh" | "bash" | "zsh" | "fish") => "Shell",
        (_, "html" | "htm") => "HTML",
        (_, "css" | "scss") => "CSS",
        (_, "go") => "Go",
        (_, "swift") => "Swift",
        (_, "sql") => "SQL",
        _ => "Plain text",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loaded(path: &str, lines: &[&str]) -> OpenFile {
        OpenFile {
            lines: lines
                .iter()
                .map(|text| Line {
                    text: text.to_string(),
                    spans: Vec::new(),
                })
                .collect(),
            loading: false,
            ..OpenFile::loading(PathBuf::from(path))
        }
    }

    fn texts(lines: &[Line]) -> Vec<&str> {
        lines.iter().map(|line| line.text.as_str()).collect()
    }

    #[test]
    fn opening_the_same_path_twice_reuses_its_tab() {
        let mut state = EditorState::default();
        assert!(state.open(PathBuf::from("/repo/a.rs")));
        assert!(state.open(PathBuf::from("/repo/b.ts")));
        assert_eq!(state.active, 1);
        assert!(!state.open(PathBuf::from("/repo/a.rs")), "already open");
        assert_eq!(state.files.len(), 2);
        assert_eq!(state.active, 0);
        assert_eq!(state.active_file().unwrap().language, "Rust");
    }

    #[test]
    fn content_lands_on_the_file_that_asked_for_it() {
        let mut state = EditorState::default();
        state.open(PathBuf::from("/repo/a.rs"));
        state.open(PathBuf::from("/repo/b.ts"));
        state.loaded(loaded("/repo/a.rs", &["fn main() {}"]));
        assert_eq!(texts(&state.files[0].lines), ["fn main() {}"]);
        assert!(!state.files[0].loading);
        assert!(state.files[1].loading, "the other tab is untouched");
        // Content for a file the user already closed is dropped.
        state.close(0);
        state.loaded(loaded("/repo/a.rs", &["late"]));
        assert_eq!(state.files.len(), 1);
    }

    #[test]
    fn re_reading_a_file_keeps_the_mode_and_the_diff_the_user_is_looking_at() {
        let mut state = EditorState::default();
        state.open(PathBuf::from("/repo/a.rs"));
        state.active_file_mut().unwrap().mode = Mode::Diff;
        state.diffed(
            Path::new("/repo/a.rs"),
            Diff {
                added: 2,
                ..Default::default()
            },
        );
        state.loaded(loaded("/repo/a.rs", &["changed on disk"]));
        let file = state.active_file().unwrap();
        assert_eq!(file.mode, Mode::Diff);
        assert_eq!(file.diff.as_ref().unwrap().added, 2);
        assert_eq!(texts(&file.lines), ["changed on disk"]);
        // A diff for a file nobody has open is dropped.
        state.diffed(Path::new("/repo/gone.rs"), Diff::default());
        assert_eq!(state.files.len(), 1);
    }

    #[test]
    fn a_selection_copies_its_text_in_either_direction() {
        let mut file = loaded("/repo/a.txt", &["año uno", "", "→ tres"]);
        let at = |row, byte| Pos { row, byte };
        assert_eq!(file.selected_text(), None);
        for (anchor, head) in [(at(0, 5), at(2, 3)), (at(2, 3), at(0, 5))] {
            file.selection = Some(Selection { anchor, head });
            assert_eq!(file.selected_text().as_deref(), Some("uno\n\n→"));
        }
        // A byte inside a character never splits it.
        file.selection = Some(Selection {
            anchor: at(0, 0),
            head: at(0, 2),
        });
        assert_eq!(file.selected_text().as_deref(), Some("a"));
        // A click selects nothing.
        file.selection = Some(Selection {
            anchor: at(1, 0),
            head: at(1, 0),
        });
        assert_eq!(file.selected_text(), None);
        file.select_all();
        assert_eq!(file.selected_text().as_deref(), Some("año uno\n\n→ tres"));
    }

    #[test]
    fn a_diff_selection_copies_only_code() {
        let mut file = loaded("/repo/a.txt", &["unused"]);
        file.mode = Mode::Diff;
        file.diff = Some(parse_unified_diff(
            "@@ -1,1 +1,1 @@\n-old\n+new\n@@ -9,1 +9,1 @@\n ctx\n",
            None,
        ));
        file.select_all();
        assert_eq!(file.selected_text().as_deref(), Some("old\nnew\nctx"));
    }

    #[test]
    fn a_selection_lasts_only_while_its_text_does() {
        let mut state = EditorState::default();
        state.open(PathBuf::from("/repo/a.txt"));
        state.loaded(loaded("/repo/a.txt", &["one"]));
        state.active_file_mut().unwrap().select_all();
        state.loaded(loaded("/repo/a.txt", &["one"]));
        assert!(state.active_file().unwrap().selection.is_some());
        state.loaded(loaded("/repo/a.txt", &["changed"]));
        assert!(state.active_file().unwrap().selection.is_none());
    }

    #[test]
    fn words_include_accents_and_underscores() {
        assert_eq!(word_at("let año_1 = 2", 6), 4..10);
        assert_eq!(word_at("let año_1 = 2", 10), 4..10);
        assert_eq!(word_at("a == b", 3), 3..4);
        assert_eq!(word_at("", 0), 0..0);
    }

    #[test]
    fn closing_keeps_the_user_on_a_neighbour_and_shuts_the_viewer_when_empty() {
        let mut state = EditorState::default();
        for name in ["a", "b", "c"] {
            state.open(PathBuf::from(format!("/repo/{name}.rs")));
        }
        state.activate(1);
        state.close(0);
        assert_eq!(state.active_file().unwrap().name(), "b.rs");
        state.close(1);
        assert_eq!(state.active_file().unwrap().name(), "b.rs");
        state.close(0);
        assert!(state.files.is_empty());
        assert!(!state.open, "no files, no viewer");
    }

    #[test]
    fn the_oldest_inactive_file_goes_when_too_many_are_open() {
        let mut state = EditorState::default();
        for i in 0..MAX_OPEN + 3 {
            state.open(PathBuf::from(format!("/repo/{i}.rs")));
        }
        assert_eq!(state.files.len(), MAX_OPEN);
        assert_eq!(
            state.active_file().unwrap().name(),
            format!("{}.rs", MAX_OPEN + 2)
        );
    }

    #[test]
    fn lines_keep_every_line_and_carry_their_own_colours() {
        let lines = split_lines("fn a() {}\r\nlet b = 2;\n", Some(Lang::Rust));
        assert_eq!(texts(&lines), ["fn a() {}", "let b = 2;", ""]);
        // `fn` and `let` are painted, each inside its own line.
        let first = &lines[0];
        assert_eq!(first.runs().first(), Some(&("fn", Some(Kind::Keyword))));
        assert!(lines[1].spans.iter().all(|(range, _)| range.end <= 10));
        // Every run together is the line again, painted or not.
        for line in &lines {
            let joined: String = line.runs().iter().map(|(text, _)| *text).collect();
            assert_eq!(joined, line.text);
        }
        // Without a grammar the text still comes through, unpainted.
        let plain = split_lines("a\nb", None);
        assert_eq!(texts(&plain), ["a", "b"]);
        assert!(plain.iter().all(|line| line.spans.is_empty()));
    }

    #[test]
    fn a_span_across_lines_is_clipped_to_each_of_them() {
        let lines = split_lines(
            "let a = 1;\n/* two\nline comment */\nlet b = 2;",
            Some(Lang::Rust),
        );
        let painted = |i: usize| -> Vec<&str> {
            lines[i]
                .runs()
                .into_iter()
                .filter(|(_, kind)| *kind == Some(Kind::Comment))
                .map(|(text, _)| text)
                .collect()
        };
        assert_eq!(painted(1), ["/* two"]);
        assert_eq!(painted(2), ["line comment */"]);
        assert!(painted(0).is_empty() && painted(3).is_empty());
    }

    #[test]
    fn diff_rows_number_both_sides_and_count_the_change() {
        let out = "diff --git a/a.rs b/a.rs\nindex 1..2 100644\n--- a/a.rs\n+++ b/a.rs\n\
                   @@ -10,3 +10,4 @@ fn main() {\n ctx\n-gone\n+new\n+also new\n ctx2\n\
                   \\ No newline at end of file\n";
        let diff = parse_unified_diff(out, Some(Lang::Rust));
        assert_eq!((diff.added, diff.removed), (2, 1));
        let rows: Vec<String> = diff
            .rows
            .iter()
            .map(|row| match row {
                DiffRow::Hunk(header) => format!("@ {header}"),
                DiffRow::Line {
                    old,
                    new,
                    change,
                    line,
                } => format!(
                    "{}{} {:?} {}",
                    old.map(|n| n.to_string()).unwrap_or_else(|| "·".into()),
                    new.map(|n| n.to_string()).unwrap_or_else(|| "·".into()),
                    change,
                    line.text
                ),
            })
            .collect();
        assert_eq!(
            rows,
            [
                "@ @@ -10,3 +10,4 @@ fn main() {",
                "99 Context ctx",
                "10· Removed gone",
                "·10 Added new",
                "·11 Added also new",
                "1112 Context ctx2",
            ]
        );
        // Nothing outside a hunk becomes a row, and no hunk means no rows.
        assert!(
            parse_unified_diff("diff --git a/a b/a\nindex 1..2\n", None)
                .rows
                .is_empty()
        );
        assert!(parse_unified_diff("", None).rows.is_empty());
    }
}
