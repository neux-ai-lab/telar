//! UTF-8 storage with grapheme cursor movement and UTF-16 IME boundaries.
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

const MAX_TEXT_BYTES: usize = 64 * 1024;

#[derive(Default, Debug)]
pub(super) struct Editor {
    pub text: String,
    pub cursor: usize,
    pub anchor: usize,
    pub marked: Option<Range<usize>>,
}

impl Editor {
    pub fn new(text: &str) -> Self {
        let text = single_line(text);
        let end = text.len();
        Self {
            text,
            cursor: end,
            anchor: end,
            marked: None,
        }
    }
    pub fn selection(&self) -> Range<usize> {
        self.anchor.min(self.cursor)..self.anchor.max(self.cursor)
    }
    pub fn utf16(&self, offset: usize) -> usize {
        let mut offset = offset.min(self.text.len());
        while !self.text.is_char_boundary(offset) {
            offset -= 1;
        }
        self.text[..offset].encode_utf16().count()
    }
    pub fn range_from_utf16(&self, range: Range<usize>) -> Range<usize> {
        let start = byte_offset(&self.text, range.start);
        let end = byte_offset(&self.text, range.end).max(start);
        start..end
    }
    pub fn move_to(&mut self, offset: usize, selecting: bool) {
        let mut offset = offset.min(self.text.len());
        while !self.text.is_char_boundary(offset) {
            offset -= 1;
        }
        self.cursor = offset;
        if !selecting {
            self.anchor = offset;
        }
        self.marked = None;
    }
    pub fn horizontal(&mut self, right: bool, selecting: bool) {
        let selection = self.selection();
        let next = if !selecting && !selection.is_empty() {
            if right {
                selection.end
            } else {
                selection.start
            }
        } else if right {
            self.text
                .grapheme_indices(true)
                .map(|(i, _)| i)
                .find(|i| *i > self.cursor)
                .unwrap_or(self.text.len())
        } else {
            self.text
                .grapheme_indices(true)
                .map(|(i, _)| i)
                .take_while(|i| *i < self.cursor)
                .last()
                .unwrap_or(0)
        };
        self.move_to(next, selecting);
    }
    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.cursor = self.text.len();
        self.marked = None;
    }
    pub fn replace(
        &mut self,
        utf16: Option<Range<usize>>,
        text: &str,
        composing: bool,
        selected: Option<Range<usize>>,
    ) {
        let range = utf16
            .map(|r| self.range_from_utf16(r))
            .or(self.marked.clone())
            .unwrap_or_else(|| self.selection());
        let mut inserted = single_line(text);
        let available = MAX_TEXT_BYTES.saturating_sub(self.text.len() - range.len());
        let mut end = inserted.len().min(available);
        while !inserted.is_char_boundary(end) {
            end -= 1;
        }
        inserted.truncate(end);
        self.text.replace_range(range.clone(), &inserted);
        self.marked = (composing && !inserted.is_empty())
            .then_some(range.start..range.start + inserted.len());
        if composing && let Some(selection) = selected {
            // Cocoa's selection is relative to the replacement, not the whole
            // document (and not the end of the previous marked range).
            self.anchor = range.start + byte_offset(&inserted, selection.start);
            self.cursor = range.start + byte_offset(&inserted, selection.end);
        } else {
            self.cursor = range.start + inserted.len();
            self.anchor = self.cursor;
        }
    }
    /// Replaces a byte range (clamped to char boundaries) and puts the cursor after it.
    pub fn replace_range(&mut self, range: Range<usize>, text: &str) {
        let start = self.boundary(range.start);
        let end = self.boundary(range.end).max(start);
        self.anchor = start;
        self.cursor = end;
        self.marked = None;
        self.replace(None, text, false, None);
    }
    fn boundary(&self, offset: usize) -> usize {
        let mut offset = offset.min(self.text.len());
        while !self.text.is_char_boundary(offset) {
            offset -= 1;
        }
        offset
    }
    pub fn delete(&mut self, forward: bool) {
        if self.selection().is_empty() {
            self.horizontal(forward, true);
        }
        self.replace(None, "", false, None);
    }
}

fn byte_offset(text: &str, utf16: usize) -> usize {
    let mut count = 0;
    for (offset, ch) in text.char_indices() {
        if count >= utf16 {
            return offset;
        }
        count += ch.len_utf16();
    }
    text.len()
}

pub(super) fn single_line(text: &str) -> String {
    let mut line: String = text
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    let mut end = line.len().min(MAX_TEXT_BYTES);
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    line.truncate(end);
    line
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selection_replaces_instead_of_appending() {
        let mut editor = Editor::new("hello");
        editor.move_to(1, false);
        editor.move_to(4, true);
        editor.replace(None, "i", false, None);
        assert_eq!(editor.text, "hio");
        assert_eq!(editor.selection(), 2..2);
        editor.select_all();
        editor.replace(None, "new", false, None);
        assert_eq!(editor.text, "new");
    }
    #[test]
    fn grapheme_deletion_keeps_unicode_intact() {
        let mut editor = Editor::new("aé👨‍👩‍👧e\u{301}");
        editor.delete(false);
        assert_eq!(editor.text, "aé👨‍👩‍👧");
        editor.delete(false);
        assert_eq!(editor.text, "aé");
        editor.move_to(0, false);
        editor.delete(true);
        assert_eq!(editor.text, "é");
    }
    #[test]
    fn composition_replaces_marked_range_and_honors_relative_utf16_selection() {
        let mut editor = Editor::new("A🙂Z");
        editor.replace(Some(1..3), "日本", true, Some(1..2));
        assert_eq!(editor.text, "A日本Z");
        assert_eq!(editor.selection(), 4..7);
        editor.replace(None, "本", true, Some(1..1));
        assert_eq!(editor.text, "A本Z");
        editor.replace(None, "語", false, None);
        assert_eq!(editor.text, "A語Z");
        assert!(editor.marked.is_none());
    }
    #[test]
    fn malformed_ime_ranges_are_clamped_without_panics() {
        let mut editor = Editor::new("A🙂Z");
        assert_eq!(editor.range_from_utf16(2..3), 5..5);
        editor.replace(Some(Range { start: 100, end: 2 }), "!", false, None);
        assert_eq!(editor.text, "A🙂Z!");
        editor.select_all();
        editor.replace(None, &"é".repeat(MAX_TEXT_BYTES), false, None);
        assert!(editor.text.len() <= MAX_TEXT_BYTES);
    }
    #[test]
    fn replace_range_inserts_completions_safely() {
        let mut editor = Editor::new("git ch rest");
        editor.replace_range(4..6, "checkout ");
        assert_eq!(editor.text, "git checkout  rest");
        assert_eq!(editor.cursor, 13);
        assert_eq!(editor.selection(), 13..13);
        // Out-of-range and mid-character ranges are clamped, never panic.
        let mut editor = Editor::new("cd é");
        editor.replace_range(4..100, "x/");
        assert_eq!(editor.text, "cd x/");
        editor.replace_range(Range { start: 9, end: 2 }, "!");
        assert_eq!(editor.text, "cd x/!");
    }
    #[test]
    fn insertion_cannot_inject_newlines_or_controls() {
        assert_eq!(single_line("safe\nunsafe"), "safe");
        assert_eq!(single_line("é\x1b\0"), "é");
    }
}
