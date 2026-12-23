//! Markdown takes two grammars: one for the blocks (headings, lists, fences)
//! and one for the text inside them (emphasis, links, code). Its constructs
//! nest — a bold run holds its own delimiters — so instead of a flat query the
//! trees are walked, each node painting whatever its children do not.
use std::cell::RefCell;
use std::ops::Range;

use tree_sitter::{Node, Parser};

use crate::{Kind, Lang, Span};

/// Deepest nesting walked; past it a node is painted whole.
const MAX_DEPTH: usize = 128;

struct Parsers {
    block: Parser,
    inline: Parser,
}

thread_local! {
    static PARSERS: RefCell<Option<Parsers>> = RefCell::new(load());
}

fn load() -> Option<Parsers> {
    let (mut block, mut inline) = (Parser::new(), Parser::new());
    block.set_language(&tree_sitter_md::LANGUAGE.into()).ok()?;
    inline
        .set_language(&tree_sitter_md::INLINE_LANGUAGE.into())
        .ok()?;
    Some(Parsers { block, inline })
}

pub(crate) fn highlights(text: &str) -> Vec<Span> {
    if text.ends_with('\n') {
        return painted(text);
    }
    // The block grammar only closes a heading or a fence at a line's end.
    let mut spans = painted(&format!("{text}\n"));
    spans.retain_mut(|span| {
        span.range.end = span.range.end.min(text.len());
        span.range.start < span.range.end
    });
    spans
}

fn painted(text: &str) -> Vec<Span> {
    PARSERS.with(|cell| {
        let mut cell = cell.borrow_mut();
        let Some(parsers) = cell.as_mut() else {
            return Vec::new();
        };
        let Some(tree) = parsers.block.parse(text, None) else {
            return Vec::new();
        };
        let mut painter = Painter {
            text,
            inline: &mut parsers.inline,
            spans: Vec::new(),
            at: 0,
        };
        painter.block(tree.root_node(), None, 0);
        painter.spans
    })
}

/// What a node paints, or `None` to keep what surrounds it.
fn kind_of(node: &str) -> Option<Kind> {
    Some(match node {
        "atx_heading" | "setext_heading" | "pipe_table_header" => Kind::Title,
        "atx_h1_marker"
        | "atx_h2_marker"
        | "atx_h3_marker"
        | "atx_h4_marker"
        | "atx_h5_marker"
        | "atx_h6_marker"
        | "setext_h1_underline"
        | "setext_h2_underline"
        | "thematic_break"
        | "block_quote_marker"
        | "block_continuation"
        | "fenced_code_block_delimiter"
        | "pipe_table_delimiter_row"
        | "|"
        | "emphasis_delimiter"
        | "code_span_delimiter" => Kind::Punctuation,
        "list_marker_plus"
        | "list_marker_minus"
        | "list_marker_star"
        | "list_marker_dot"
        | "list_marker_parenthesis"
        | "task_list_marker_checked"
        | "task_list_marker_unchecked" => Kind::Marker,
        "info_string" => Kind::Type,
        "code_span" | "link_title" => Kind::String,
        "strong_emphasis" => Kind::Strong,
        "emphasis" => Kind::Emphasis,
        "link_text" | "link_label" | "image_description" | "uri_autolink" | "email_autolink" => {
            Kind::Link
        }
        "link_destination" | "plus_metadata" => Kind::Comment,
        "html_tag" => Kind::Constant,
        "backslash_escape" | "entity_reference" | "numeric_character_reference" => Kind::Constant,
        _ => return None,
    })
}

struct Painter<'a> {
    text: &'a str,
    inline: &'a mut Parser,
    spans: Vec<Span>,
    /// End of what is already decided: nothing before it is painted again, so
    /// spans come out sorted and never overlap.
    at: usize,
}

impl Painter<'_> {
    /// Paints from where the last span ended up to `end`.
    fn upto(&mut self, end: usize, kind: Option<Kind>) {
        let end = end.min(self.text.len());
        if end <= self.at {
            return;
        }
        if let Some(kind) = kind {
            match self.spans.last_mut() {
                Some(last) if last.kind == kind && last.range.end == self.at => {
                    last.range.end = end;
                }
                _ => self.spans.push(Span {
                    range: self.at..end,
                    kind,
                }),
            }
        }
        self.at = end;
    }

    fn block(&mut self, node: Node, around: Option<Kind>, depth: usize) {
        let kind = kind_of(node.kind()).or(around);
        match node.kind() {
            "inline" | "pipe_table_cell" => return self.prose(node, kind),
            "minus_metadata" => {
                self.code(node.byte_range(), Lang::Yaml);
                return self.upto(node.end_byte(), None);
            }
            "html_block" => return self.html(node.byte_range()),
            "fenced_code_block" => return self.fence(node, depth),
            _ => {}
        }
        self.children(node, kind, depth, Self::block);
    }

    fn span(&mut self, node: Node, around: Option<Kind>, depth: usize) {
        self.children(node, kind_of(node.kind()).or(around), depth, Self::span);
    }

    /// Paints a node's children with `paint` and what is between them as `kind`.
    fn children(
        &mut self,
        node: Node,
        kind: Option<Kind>,
        depth: usize,
        paint: fn(&mut Self, Node, Option<Kind>, usize),
    ) {
        if depth < MAX_DEPTH {
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                self.upto(child.start_byte(), kind);
                paint(self, child, kind, depth + 1);
            }
        }
        self.upto(node.end_byte(), kind);
    }

    /// The text of a paragraph, heading or cell, through the inline grammar.
    fn prose(&mut self, node: Node, kind: Option<Kind>) {
        // Quote markers inside a paragraph belong to the block tree.
        let mut ranges = Vec::new();
        let mut rest = node.range();
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            let hole = child.range();
            if hole.start_byte > rest.start_byte {
                ranges.push(tree_sitter::Range {
                    end_byte: hole.start_byte,
                    end_point: hole.start_point,
                    ..rest
                });
            }
            rest.start_byte = hole.end_byte;
            rest.start_point = hole.end_point;
        }
        if rest.start_byte < rest.end_byte {
            ranges.push(rest);
        }
        let tree = (!ranges.is_empty() && self.inline.set_included_ranges(&ranges).is_ok())
            .then(|| self.inline.parse(self.text, None))
            .flatten();
        if let Some(tree) = tree {
            self.span(tree.root_node(), kind, 0);
        }
        self.upto(node.end_byte(), kind);
    }

    /// A code block, painted as the language it names when Telar knows it.
    fn fence(&mut self, node: Node, depth: usize) {
        let mut lang = None;
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            self.upto(child.start_byte(), None);
            match child.kind() {
                "info_string" => {
                    lang = self.text[child.byte_range()]
                        .split(|ch: char| ch.is_whitespace() || ",{".contains(ch))
                        .next()
                        .and_then(Lang::of_fence);
                    self.upto(child.end_byte(), Some(Kind::Type));
                }
                "code_fence_content" => {
                    let range = child.byte_range();
                    // A Markdown sample stays plain: the parsers are in use.
                    if let Some(lang) = lang.filter(|lang| *lang != Lang::Markdown) {
                        self.code(range.clone(), lang);
                    }
                    self.upto(range.end, None);
                }
                _ => self.block(child, None, depth + 1),
            }
        }
        self.upto(node.end_byte(), None);
    }

    fn code(&mut self, range: Range<usize>, lang: Lang) {
        for span in crate::highlights(lang, &self.text[range.clone()]) {
            self.upto(range.start + span.range.start, None);
            self.upto(range.start + span.range.end, Some(span.kind));
        }
    }

    /// Raw HTML: its tags stand out from the text they hold.
    fn html(&mut self, range: Range<usize>) {
        let mut from = range.start;
        while let Some(open) = self.text[from..range.end].find('<').map(|i| from + i) {
            let end = self.text[open..range.end]
                .find('>')
                .map_or(range.end, |i| open + i + 1);
            self.upto(open, None);
            self.upto(end, Some(Kind::Constant));
            from = end;
        }
        self.upto(range.end, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn painted(text: &str, kind: Kind) -> Vec<&str> {
        highlights(text)
            .into_iter()
            .filter(|span| span.kind == kind)
            .map(|span| text[span.range].trim())
            .filter(|text| !text.is_empty())
            .collect()
    }

    #[test]
    fn headings_lists_links_code_and_emphasis() {
        let text = "# Telar\n\nA **bold** and *soft* `run` [docs](https://x.dev).\n\n- one\n2. two\n\n> quoted\n> again\n";
        assert_eq!(painted(text, Kind::Title), ["Telar"]);
        assert_eq!(painted(text, Kind::Strong), ["bold"]);
        assert_eq!(painted(text, Kind::Emphasis), ["soft"]);
        assert_eq!(painted(text, Kind::String), ["run"]);
        assert_eq!(painted(text, Kind::Link), ["docs"]);
        assert_eq!(painted(text, Kind::Comment), ["https://x.dev"]);
        assert_eq!(painted(text, Kind::Marker), ["-", "2."]);
        assert!(painted(text, Kind::Punctuation).contains(&"#"));
    }

    #[test]
    fn fences_are_painted_as_their_language() {
        let text = "```rust\nfn main() {}\n```\n\n```sh\necho hi # c\n```\n\n```\nfn plain\n```\n";
        assert_eq!(painted(text, Kind::Keyword), ["fn"]);
        assert_eq!(painted(text, Kind::Comment), ["# c"]);
        assert_eq!(painted(text, Kind::Type), ["rust", "sh"]);
    }

    #[test]
    fn tables_and_html_are_painted() {
        let text = "| Key | Does |\n|---|---|\n| `a` | b |\n\n<p align=\"center\">\nhi\n</p>\n";
        assert_eq!(painted(text, Kind::Title), ["Key", "Does"]);
        assert_eq!(painted(text, Kind::String), ["a"]);
        assert_eq!(
            painted(text, Kind::Constant),
            ["<p align=\"center\">", "</p>"]
        );
    }

    #[test]
    fn front_matter_is_painted_as_yaml() {
        assert_eq!(painted("---\ntitle: x\n---\n\n# y\n", Kind::Key), ["title"]);
    }

    /// The diff paints line by line, so a line has to do without its newline.
    #[test]
    fn a_lone_line_is_painted() {
        assert_eq!(painted("## Run", Kind::Title), ["Run"]);
        assert_eq!(painted("- **a**", Kind::Strong), ["a"]);
    }

    #[test]
    fn spans_are_sorted_and_odd_input_is_fine() {
        let deep = "> ".repeat(500) + "x";
        for text in [
            "",
            "\n",
            "```rust\nfn",
            "ñandú **日本** 🙂 [a](",
            "| a |\n|",
            "---\ntitle: x\n---\n# y",
            "```md\n# x\n```",
            &deep,
            include_str!("../../../docs/DEVELOPMENT.md"),
        ] {
            let spans = highlights(text);
            for pair in spans.windows(2) {
                assert!(pair[0].range.end <= pair[1].range.start, "{pair:?}");
            }
            for span in spans {
                assert!(text.get(span.range).is_some());
            }
        }
    }
}
