//! Syntax highlighting of the composer line with tree-sitter-bash.
use std::cell::RefCell;
use std::ops::Range;
use tree_sitter::{Node, Parser};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HlKind {
    Command,
    Flag,
    Path,
    String,
    Variable,
    Operator,
    Comment,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Highlight {
    pub range: Range<usize>,
    pub kind: HlKind,
}

thread_local! {
    static PARSER: RefCell<Option<Parser>> = const { RefCell::new(None) };
}

/// Non-overlapping highlight spans in byte order. Empty if the grammar fails to load.
pub fn highlights(line: &str) -> Vec<Highlight> {
    PARSER.with(|cell| {
        let mut cell = cell.borrow_mut();
        if cell.is_none() {
            let mut parser = Parser::new();
            if parser
                .set_language(&tree_sitter_bash::LANGUAGE.into())
                .is_err()
            {
                return Vec::new();
            }
            *cell = Some(parser);
        }
        let parser = cell.as_mut().expect("initialized");
        let Some(tree) = parser.parse(line, None) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        walk(tree.root_node(), line, &mut out);
        out.sort_by_key(|h| h.range.start);
        // Drop any overlap (nested nodes are pruned in `walk`, this is a safety net).
        let mut end = 0;
        out.retain(|h| {
            let keep = h.range.start >= end;
            if keep {
                end = h.range.end;
            }
            keep
        });
        out
    })
}

fn walk(node: Node, line: &str, out: &mut Vec<Highlight>) {
    let range = node.byte_range();
    let push = |out: &mut Vec<Highlight>, kind| {
        if range.end <= line.len() && range.start < range.end {
            out.push(Highlight {
                range: range.clone(),
                kind,
            });
        }
    };
    match node.kind() {
        "command_name" => return push(out, HlKind::Command),
        "string" | "raw_string" | "ansi_c_string" | "translated_string" | "heredoc_body" => {
            return push(out, HlKind::String);
        }
        "simple_expansion" | "expansion" => return push(out, HlKind::Variable),
        "variable_name" => return push(out, HlKind::Variable),
        "comment" => return push(out, HlKind::Comment),
        "word"
            if node.parent().is_some_and(|p| p.kind() == "command")
                && line.get(range.clone()).is_some_and(|t| t.starts_with('-')) =>
        {
            return push(out, HlKind::Flag);
        }
        "word"
            if line.get(range.clone()).is_some_and(|word| {
                word.contains('/') && !word.contains("://") && !word.starts_with('-')
            }) =>
        {
            return push(out, HlKind::Path);
        }
        "|" | "|&" | "&&" | "||" | ";" | "&" | ">" | ">>" | "<" | "&>" | ">&" | "<<" => {
            return push(out, HlKind::Operator);
        }
        _ => {}
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        walk(child, line, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlights_commands_flags_strings_and_operators() {
        let line = "git commit -m \"msg $X\" && echo $HOME > ./out # done";
        let hl = highlights(line);
        let of = |kind| {
            hl.iter()
                .filter(|h| h.kind == kind)
                .map(|h| &line[h.range.clone()])
                .collect::<Vec<_>>()
        };
        assert_eq!(of(HlKind::Command), ["git", "echo"]);
        assert_eq!(of(HlKind::Flag), ["-m"]);
        assert_eq!(of(HlKind::String), ["\"msg $X\""]);
        assert_eq!(of(HlKind::Variable), ["$HOME"]);
        assert_eq!(of(HlKind::Path), ["./out"]);
        assert!(of(HlKind::Operator).contains(&"&&"));
        assert_eq!(of(HlKind::Comment), ["# done"]);
        // Incomplete input still highlights what it can, without panicking.
        let _ = highlights("echo \"unterminated $(");
        let _ = highlights("ñandú 日本 🙂");
    }
}
