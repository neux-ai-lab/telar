//! Syntax highlighting for Telar's file viewer: text in, coloured spans out.
//!
//! Each language is a tree-sitter grammar plus the highlight query its own
//! crate ships; the capture names those queries use are mapped onto the small
//! set of kinds the viewer knows how to paint. No UI and no I/O, so the whole
//! thing is testable and runs wherever the caller puts it — in Telar's case on
//! the background executor, once per file, never per frame.
mod markdown;

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::path::Path;

use streaming_iterator::StreamingIterator;
use tree_sitter::{Parser, Query, QueryCursor};

/// What a span of text is, as far as colour is concerned.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Keyword,
    Type,
    Function,
    Constant,
    String,
    Comment,
    Property,
    /// The name of a setting, in the languages made of them.
    Key,
    Operator,
    Punctuation,
    /// Prose, from here on: only Markdown has these.
    Title,
    Strong,
    Emphasis,
    Link,
    /// A list bullet or number.
    Marker,
}

/// A run of bytes of the text, and what to paint it as.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub range: Range<usize>,
    pub kind: Kind,
}

/// A language Telar can highlight. Anything else is shown unpainted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lang {
    Rust,
    TypeScript,
    Tsx,
    JavaScript,
    Python,
    Json,
    Toml,
    Yaml,
    Html,
    Css,
    Go,
    Bash,
    Markdown,
}

impl Lang {
    /// The grammar for a path, by extension and by well-known file names.
    pub fn of_path(path: &Path) -> Option<Self> {
        let name = path.file_name()?.to_string_lossy().to_lowercase();
        let extension = name.rsplit_once('.').map(|(_, ext)| ext).unwrap_or("");
        Some(match (name.as_str(), extension) {
            (".bashrc" | ".zshrc" | ".profile", _) => Self::Bash,
            (_, "rs") => Self::Rust,
            (_, "tsx") => Self::Tsx,
            (_, "ts" | "mts" | "cts") => Self::TypeScript,
            // The JSX dialect of the TypeScript grammar also parses plain JSX.
            (_, "jsx") => Self::Tsx,
            (_, "js" | "mjs" | "cjs") => Self::JavaScript,
            (_, "py" | "pyi") => Self::Python,
            (_, "json" | "jsonc") => Self::Json,
            ("cargo.lock" | "poetry.lock" | "uv.lock", _) | (_, "toml") => Self::Toml,
            (_, "yaml" | "yml") => Self::Yaml,
            (_, "html" | "htm") => Self::Html,
            (_, "css") => Self::Css,
            (_, "go") => Self::Go,
            (_, "sh" | "bash" | "zsh") => Self::Bash,
            (_, "md" | "markdown") => Self::Markdown,
            _ => return None,
        })
    }

    /// The grammar for the name a Markdown code fence gives, such as `rust`.
    fn of_fence(name: &str) -> Option<Self> {
        Some(match name.to_lowercase().as_str() {
            "rust" => Self::Rust,
            "typescript" => Self::TypeScript,
            "javascript" => Self::JavaScript,
            "python" => Self::Python,
            "golang" => Self::Go,
            "shell" | "console" | "fish" => Self::Bash,
            // The rest are named by their extension: `rs`, `ts`, `sh`…
            extension => return Self::of_path(Path::new(&format!("f.{extension}"))),
        })
    }

    fn language(self) -> tree_sitter::Language {
        match self {
            Self::Rust => tree_sitter_rust::LANGUAGE.into(),
            Self::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Self::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
            Self::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
            Self::Python => tree_sitter_python::LANGUAGE.into(),
            Self::Json => tree_sitter_json::LANGUAGE.into(),
            Self::Toml => tree_sitter_toml_ng::LANGUAGE.into(),
            Self::Yaml => tree_sitter_yaml::LANGUAGE.into(),
            Self::Html => tree_sitter_html::LANGUAGE.into(),
            Self::Css => tree_sitter_css::LANGUAGE.into(),
            Self::Go => tree_sitter_go::LANGUAGE.into(),
            Self::Bash => tree_sitter_bash::LANGUAGE.into(),
            Self::Markdown => tree_sitter_md::LANGUAGE.into(),
        }
    }

    /// Highlight queries to try, best first: the TypeScript grammars want the
    /// JavaScript query as well, but only accept it on some versions, so a
    /// narrower query is kept as a fallback.
    fn queries(self) -> Vec<String> {
        let js = tree_sitter_javascript::HIGHLIGHT_QUERY;
        match self {
            Self::Rust => vec![tree_sitter_rust::HIGHLIGHTS_QUERY.to_string()],
            Self::TypeScript | Self::Tsx => vec![
                format!("{js}\n{}", tree_sitter_typescript::HIGHLIGHTS_QUERY),
                tree_sitter_typescript::HIGHLIGHTS_QUERY.to_string(),
            ],
            Self::JavaScript => vec![js.to_string()],
            Self::Python => vec![tree_sitter_python::HIGHLIGHTS_QUERY.to_string()],
            Self::Json => vec![tree_sitter_json::HIGHLIGHTS_QUERY.to_string()],
            // Its own query paints keys like the table names above them.
            Self::Toml => vec![format!(
                "{}\n{TOML_KEYS}",
                tree_sitter_toml_ng::HIGHLIGHTS_QUERY
            )],
            // The only properties of YAML are its keys.
            Self::Yaml => vec![tree_sitter_yaml::HIGHLIGHTS_QUERY.replace("@property", "@key")],
            // Tags and attributes would otherwise look the same.
            Self::Html => vec![tree_sitter_html::HIGHLIGHTS_QUERY.replace("@attribute", "@type")],
            Self::Css => vec![
                tree_sitter_css::HIGHLIGHTS_QUERY
                    .replace("(class_name) @property", "(class_name) @type")
                    .replace("(id_name) @property", "(id_name) @type")
                    .replace("@property", "@key")
                    .replace("@variable", "@key"),
            ],
            Self::Go => vec![tree_sitter_go::HIGHLIGHTS_QUERY.to_string()],
            Self::Bash => vec![tree_sitter_bash::HIGHLIGHT_QUERY.to_string()],
            // Painted from its two trees, in `markdown`.
            Self::Markdown => Vec::new(),
        }
    }
}

/// Keys of TOML's `key = value`, plain, quoted or dotted.
const TOML_KEYS: &str = "
(pair [(bare_key) (quoted_key)] @key)
(pair (dotted_key [(bare_key) (quoted_key)] @key))
(pair (dotted_key (dotted_key [(bare_key) (quoted_key)] @key)))
";

/// Capture name of a highlight query to one of our kinds. Queries name captures
/// in dotted families (`function.method`, `string.special`), so the first
/// segment decides and the rest only narrows it.
fn kind_of(capture: &str) -> Option<Kind> {
    if capture == "string.special.key" {
        return Some(Kind::Key);
    }
    let family = capture.split('.').next().unwrap_or(capture);
    Some(match family {
        "keyword" | "conditional" | "repeat" | "include" | "exception" | "storageclass"
        | "keyword_" => Kind::Keyword,
        "type" | "constructor" | "namespace" | "module" | "class" => Kind::Type,
        "function" | "method" => Kind::Function,
        // Literals: queries spell numbers `constant.builtin` as often as `number`.
        "constant" | "boolean" | "number" | "float" | "attribute" | "label" | "tag" => {
            Kind::Constant
        }
        "string" | "character" | "escape" | "text" => Kind::String,
        "comment" => Kind::Comment,
        "property" | "field" | "variable" => Kind::Property,
        "key" => Kind::Key,
        "operator" => Kind::Operator,
        "punctuation" | "delimiter" => Kind::Punctuation,
        _ => return None,
    })
}

/// A grammar ready to use: its parser and the compiled query, or nothing at all
/// when either failed to load — a broken grammar leaves text unpainted instead
/// of taking the caller down.
struct Grammar {
    parser: Parser,
    query: Query,
    kinds: Vec<Option<Kind>>,
}

thread_local! {
    static GRAMMARS: RefCell<HashMap<Lang, Option<Grammar>>> = RefCell::new(HashMap::new());
}

fn load(lang: Lang) -> Option<Grammar> {
    let language = lang.language();
    let mut parser = Parser::new();
    parser.set_language(&language).ok()?;
    let query = lang
        .queries()
        .into_iter()
        .find_map(|source| Query::new(&language, &source).ok())?;
    let kinds = query
        .capture_names()
        .iter()
        .map(|name| kind_of(name))
        .collect();
    Some(Grammar {
        parser,
        query,
        kinds,
    })
}

/// Spans of `text`, sorted by start and never overlapping. Empty when the
/// grammar or its query could not be loaded.
///
/// Where captures overlap, the narrowest one that starts first wins: highlight
/// queries capture the leaves that carry the colour inside broader nodes. A key
/// wins over the plain string it also is.
pub fn highlights(lang: Lang, text: &str) -> Vec<Span> {
    if lang == Lang::Markdown {
        return markdown::highlights(text);
    }
    GRAMMARS.with(|cell| {
        let mut cell = cell.borrow_mut();
        let grammar = cell.entry(lang).or_insert_with(|| load(lang));
        let Some(grammar) = grammar.as_mut() else {
            return Vec::new();
        };
        let Some(tree) = grammar.parser.parse(text, None) else {
            return Vec::new();
        };
        let mut found: Vec<Span> = Vec::new();
        let mut cursor = QueryCursor::new();
        let mut matches = cursor.matches(&grammar.query, tree.root_node(), text.as_bytes());
        while let Some(m) = matches.next() {
            for capture in m.captures {
                let Some(Some(kind)) = grammar.kinds.get(capture.index as usize).copied() else {
                    continue;
                };
                let range = capture.node.byte_range();
                if range.start < range.end && range.end <= text.len() {
                    found.push(Span { range, kind });
                }
            }
        }
        found.sort_by_key(|span| {
            let len = span.range.end - span.range.start;
            (span.range.start, len, span.kind != Kind::Key)
        });
        let mut end = 0;
        found.retain(|span| {
            let keep = span.range.start >= end;
            if keep {
                end = span.range.end;
            }
            keep
        });
        found
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn painted(lang: Lang, text: &str, kind: Kind) -> Vec<&str> {
        highlights(lang, text)
            .into_iter()
            .filter(|span| span.kind == kind)
            .map(|span| &text[span.range])
            .collect()
    }

    #[test]
    fn rust_keywords_strings_numbers_and_comments() {
        let text = "// hi\nfn main() { let x: u8 = 7; println!(\"ok\"); }";
        assert!(painted(Lang::Rust, text, Kind::Keyword).contains(&"fn"));
        assert!(painted(Lang::Rust, text, Kind::Keyword).contains(&"let"));
        assert_eq!(painted(Lang::Rust, text, Kind::Comment), ["// hi"]);
        assert_eq!(painted(Lang::Rust, text, Kind::Constant), ["7"]);
        assert_eq!(painted(Lang::Rust, text, Kind::String), ["\"ok\""]);
        assert!(painted(Lang::Rust, text, Kind::Type).contains(&"u8"));
    }

    #[test]
    fn typescript_and_tsx_load_their_queries() {
        let text = "const n: number = 1; // c\nexport function f(): string { return \"s\" }";
        assert!(painted(Lang::TypeScript, text, Kind::Keyword).contains(&"const"));
        assert_eq!(painted(Lang::TypeScript, text, Kind::Comment), ["// c"]);
        assert_eq!(painted(Lang::TypeScript, text, Kind::String), ["\"s\""]);
        let tsx = "const A = () => <div className=\"x\">{1}</div>;";
        assert!(!highlights(Lang::Tsx, tsx).is_empty());
    }

    #[test]
    fn other_languages_produce_spans_and_paths_pick_a_grammar() {
        assert!(!highlights(Lang::Python, "def f(x):\n    return 'a'  # c").is_empty());
        assert!(!highlights(Lang::Json, "{\"a\": 1}").is_empty());
        assert!(!highlights(Lang::JavaScript, "let a = 1 // c").is_empty());
        assert!(!highlights(Lang::Bash, "echo \"$HOME\" # c").is_empty());
        assert_eq!(Lang::of_path(Path::new("a/b.rs")), Some(Lang::Rust));
        assert_eq!(Lang::of_path(Path::new("page.tsx")), Some(Lang::Tsx));
        assert_eq!(Lang::of_path(Path::new("corti.ts")), Some(Lang::TypeScript));
        assert_eq!(Lang::of_path(Path::new("x.toml")), Some(Lang::Toml));
        assert_eq!(Lang::of_path(Path::new("Cargo.lock")), Some(Lang::Toml));
        assert_eq!(Lang::of_path(Path::new("ci.yml")), Some(Lang::Yaml));
        assert_eq!(Lang::of_path(Path::new("x.txt")), None);
        assert_eq!(Lang::of_path(Path::new("noext")), None);
    }

    #[test]
    fn settings_files_tell_keys_from_values() {
        let toml = "# c\n[package]\nname = \"x\"\na.b.c = 1\n\"q\" = true\n";
        assert_eq!(
            painted(Lang::Toml, toml, Kind::Key),
            ["name", "a", "b", "c", "\"q\""]
        );
        assert_eq!(painted(Lang::Toml, toml, Kind::Type), ["package"]);
        assert_eq!(painted(Lang::Toml, toml, Kind::String), ["\"x\""]);
        assert_eq!(painted(Lang::Toml, toml, Kind::Constant), ["1", "true"]);
        assert_eq!(painted(Lang::Toml, toml, Kind::Comment), ["# c"]);

        let yaml = "# c\non: push\n\"q\": 1\njobs:\n  - { run: true }\n";
        assert_eq!(
            painted(Lang::Yaml, yaml, Kind::Key),
            ["on", "\"q\"", "jobs", "run"]
        );
        assert_eq!(painted(Lang::Yaml, yaml, Kind::String), ["push"]);
        assert_eq!(painted(Lang::Yaml, yaml, Kind::Constant), ["1", "true"]);
        assert_eq!(painted(Lang::Yaml, yaml, Kind::Comment), ["# c"]);

        let json = "{\"a\": \"b\"}";
        assert_eq!(painted(Lang::Json, json, Kind::Key), ["\"a\""]);
        assert_eq!(painted(Lang::Json, json, Kind::String), ["\"b\""]);

        // The diff paints one line at a time, without its newline.
        assert_eq!(painted(Lang::Toml, "name = 1", Kind::Key), ["name"]);
        assert_eq!(painted(Lang::Yaml, "  name: x", Kind::Key), ["name"]);
    }

    #[test]
    fn web_and_go_files_are_painted() {
        let html = "<p class=\"x\">hi</p>";
        assert_eq!(painted(Lang::Html, html, Kind::Constant), ["p", "p"]);
        assert_eq!(painted(Lang::Html, html, Kind::Type), ["class"]);
        let css = ".box { color: red; --gap: 4px; }";
        assert_eq!(painted(Lang::Css, css, Kind::Key), ["color", "--gap"]);
        assert!(painted(Lang::Css, css, Kind::Type).contains(&"box"));
        let go = "package main\nfunc f() string { return \"s\" } // c\n";
        assert_eq!(
            painted(Lang::Go, go, Kind::Keyword),
            ["package", "func", "return"]
        );
        assert_eq!(painted(Lang::Go, go, Kind::Function), ["f"]);
        assert_eq!(painted(Lang::Go, go, Kind::Comment), ["// c"]);
    }

    #[test]
    fn spans_never_overlap_and_broken_input_is_fine() {
        let text = "fn f() { let s = \"a\"; /* c */ }\nstruct S { n: i32 }\n";
        let spans = highlights(Lang::Rust, text);
        for pair in spans.windows(2) {
            assert!(pair[0].range.end <= pair[1].range.start, "{pair:?}");
        }
        // Truncated and non-ASCII input must not panic or run past the text.
        for broken in ["fn f( {", "const x = \"unterminated", "ñandú 日本 🙂"] {
            for span in highlights(Lang::Rust, broken) {
                assert!(broken.get(span.range).is_some());
            }
        }
    }
}
