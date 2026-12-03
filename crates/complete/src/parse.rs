//! Cursor context: which simple command the cursor is in, its words, and the word
//! under the cursor. A small quote-aware lexer over `line[..cursor]` is used here
//! because the input is usually incomplete (`git checkout "fea`), which a grammar
//! reports as an error tree; tree-sitter is used for highlighting (`highlight.rs`).
use std::ops::Range;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Quote {
    #[default]
    None,
    Single,
    Double,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Word {
    /// Byte range in the line (for the current word: start..cursor).
    pub range: Range<usize>,
    /// Source text, quotes and escapes included.
    pub raw: String,
    /// Shell value: quotes removed, escapes applied.
    pub value: String,
    /// Quote style the word started with (decides how replacements are quoted).
    pub quote: Quote,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenKind {
    Command,
    Flag,
    Argument,
    /// After `>`, `<`, `>>`…: always a path.
    Redirect,
    /// Inside `$NAME` / `${NAME`.
    Variable,
}

#[derive(Clone, Debug)]
pub struct LineInfo {
    /// Finished words of the current simple command, before the cursor word.
    pub words: Vec<Word>,
    /// Index into `words` of the command name, after assignments and prefixes like `sudo`.
    pub command: Option<usize>,
    pub current: Word,
    pub kind: TokenKind,
    /// For `TokenKind::Variable`: byte range of the partial name and whether it is braced.
    pub variable: Option<(Range<usize>, bool)>,
}

impl LineInfo {
    pub fn command_name(&self) -> Option<&str> {
        self.command.map(|i| self.words[i].value.as_str())
    }
    /// Words after the command name, before the cursor word.
    pub fn args(&self) -> &[Word] {
        self.command.map(|i| &self.words[i + 1..]).unwrap_or(&[])
    }
    pub fn previous(&self) -> Option<&Word> {
        self.words.last()
    }
}

/// Commands that run their first non-flag argument as a command.
const PREFIXES: &[&str] = &[
    "sudo",
    "doas",
    "env",
    "time",
    "nohup",
    "exec",
    "command",
    "builtin",
    "nice",
    "caffeinate",
    "xargs",
    "watch",
    "noglob",
];

pub fn parse(line: &str, cursor: usize) -> LineInfo {
    let mut cursor = cursor.min(line.len());
    while !line.is_char_boundary(cursor) {
        cursor -= 1;
    }
    let mut lx = Lexer::default();
    let src = &line[..cursor];
    let mut chars = src.char_indices().peekable();
    while let Some((i, ch)) = chars.next() {
        let next = chars.peek().map(|(_, c)| *c);
        match lx.quote {
            Quote::Single => {
                if ch == '\'' {
                    lx.quote = Quote::None;
                } else {
                    lx.value.push(ch);
                }
                lx.extend(i, ch);
                continue;
            }
            Quote::Double => {
                if lx.escaped {
                    lx.escaped = false;
                    if !matches!(ch, '"' | '\\' | '$' | '`') {
                        lx.value.push('\\');
                    }
                    lx.value.push(ch);
                } else if ch == '\\' {
                    lx.escaped = true;
                } else if ch == '"' {
                    lx.quote = Quote::None;
                } else {
                    if ch == '$' {
                        lx.dollar = Some(i);
                    }
                    lx.value.push(ch);
                }
                lx.extend(i, ch);
                continue;
            }
            Quote::None => {}
        }
        if lx.escaped {
            lx.escaped = false;
            lx.value.push(ch);
            lx.extend(i, ch);
            continue;
        }
        match ch {
            '\\' => {
                lx.begin(i);
                lx.escaped = true;
                lx.extend(i, ch);
            }
            '\'' | '"' => {
                lx.begin(i);
                if lx.raw.is_empty() {
                    lx.word_quote = if ch == '"' {
                        Quote::Double
                    } else {
                        Quote::Single
                    };
                }
                lx.quote = if ch == '"' {
                    Quote::Double
                } else {
                    Quote::Single
                };
                lx.extend(i, ch);
            }
            c if c.is_whitespace() => lx.finish(),
            '|' | '&' | ';' | '(' | ')' | '`' | '{' | '}' if lx.raw.is_empty() || ch != '{' => {
                // `{` only separates at word start (`{ cmd; }`), not in `${…}`/`a{b,c}`.
                if ch == '}' && lx.dollar.is_some() {
                    lx.dollar = None;
                    lx.value.push(ch);
                    lx.extend(i, ch);
                    continue;
                }
                if lx.raw.ends_with('$') && ch == '(' {
                    // `$(` opens a nested command.
                    lx.raw.clear();
                    lx.value.clear();
                    lx.start = None;
                }
                lx.finish();
                lx.reset_command();
            }
            '>' | '<' => {
                if !lx.raw.is_empty() && lx.raw.chars().all(|c| c.is_ascii_digit()) {
                    // `2>`: the fd number is part of the operator.
                    lx.raw.clear();
                    lx.value.clear();
                    lx.start = None;
                }
                lx.finish();
                lx.redirect = true;
                if next == Some('&') {
                    chars.next();
                }
            }
            '#' if lx.raw.is_empty() => {
                // Comment: nothing after it can be completed.
                return LineInfo {
                    words: vec![],
                    command: None,
                    current: Word {
                        range: cursor..cursor,
                        ..Word::default()
                    },
                    kind: TokenKind::Argument,
                    variable: None,
                };
            }
            _ => {
                lx.begin(i);
                if ch == '$' {
                    lx.dollar = Some(i);
                }
                lx.value.push(ch);
                lx.extend(i, ch);
            }
        }
    }
    let start = lx.start.unwrap_or(cursor);
    let current = Word {
        range: start..cursor,
        raw: std::mem::take(&mut lx.raw),
        value: std::mem::take(&mut lx.value),
        quote: lx.word_quote,
    };
    let command = command_index(&lx.words);
    let variable = lx
        .dollar
        .filter(|_| lx.quote != Quote::Single)
        .and_then(|d| variable_at(line, d, cursor));
    let kind = if variable.is_some() {
        TokenKind::Variable
    } else if lx.redirect {
        TokenKind::Redirect
    } else if command.is_none() && !current.value.starts_with('-') {
        // Every finished word was an assignment, prefix or prefix flag.
        TokenKind::Command
    } else if current.value.starts_with('-') && current.quote == Quote::None {
        TokenKind::Flag
    } else {
        TokenKind::Argument
    };
    LineInfo {
        words: lx.words,
        command,
        current,
        kind,
        variable,
    }
}

#[derive(Default)]
struct Lexer {
    words: Vec<Word>,
    raw: String,
    value: String,
    start: Option<usize>,
    quote: Quote,
    word_quote: Quote,
    escaped: bool,
    redirect: bool,
    dollar: Option<usize>,
}

impl Lexer {
    fn begin(&mut self, i: usize) {
        if self.start.is_none() {
            self.start = Some(i);
        }
    }
    fn extend(&mut self, i: usize, ch: char) {
        self.begin(i);
        self.raw.push(ch);
    }
    fn finish(&mut self) {
        self.dollar = None;
        let Some(start) = self.start.take() else {
            return;
        };
        let raw = std::mem::take(&mut self.raw);
        let word = Word {
            range: start..start + raw.len(),
            raw,
            value: std::mem::take(&mut self.value),
            quote: std::mem::take(&mut self.word_quote),
        };
        if std::mem::take(&mut self.redirect) {
            // Redirect targets are not arguments of the command.
            return;
        }
        self.words.push(word);
    }
    fn reset_command(&mut self) {
        self.words.clear();
        self.redirect = false;
    }
}

fn is_assignment(word: &Word) -> bool {
    word.quote == Quote::None
        && word.raw.split_once('=').is_some_and(|(name, _)| {
            !name.is_empty()
                && !name.starts_with(|c: char| c.is_ascii_digit())
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        })
}

/// Index of the command word: skips `VAR=x` and prefix commands with their flags.
fn command_index(words: &[Word]) -> Option<usize> {
    let mut i = 0;
    while i < words.len() {
        let w = &words[i];
        if is_assignment(w) {
            i += 1;
            continue;
        }
        if PREFIXES.contains(&w.value.as_str()) {
            i += 1;
            while i < words.len() && (words[i].value.starts_with('-') || is_assignment(&words[i])) {
                i += 1;
            }
            continue;
        }
        return Some(i);
    }
    None
}

/// `$NA|` or `${NA|` ending at the cursor.
fn variable_at(line: &str, dollar: usize, cursor: usize) -> Option<(Range<usize>, bool)> {
    let after = &line[dollar + 1..cursor];
    let (braced, name_start) = match after.strip_prefix('{') {
        Some(_) => (true, dollar + 2),
        None => (false, dollar + 1),
    };
    let name = &line[name_start..cursor];
    name.chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_')
        .then_some((name_start..cursor, braced))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at_end(line: &str) -> LineInfo {
        parse(line, line.len())
    }

    #[test]
    fn command_position_and_arguments() {
        let info = at_end("gi");
        assert_eq!(info.kind, TokenKind::Command);
        assert_eq!(info.current.range, 0..2);
        let info = at_end("git che");
        assert_eq!(info.command_name(), Some("git"));
        assert_eq!(info.kind, TokenKind::Argument);
        assert_eq!(info.current.value, "che");
        let info = at_end("git checkout ");
        assert_eq!(info.current.range, 13..13);
        assert_eq!(info.args().len(), 1);
        assert_eq!(at_end("ls --co").kind, TokenKind::Flag);
    }

    #[test]
    fn operators_start_new_commands() {
        for line in ["make && gi", "cat x | gi", "a; gi", "echo $(gi", "(gi"] {
            let info = at_end(line);
            assert_eq!(info.kind, TokenKind::Command, "{line}");
            assert_eq!(info.current.value, "gi", "{line}");
        }
        assert_eq!(at_end("FOO=1 sudo -E gi").kind, TokenKind::Command);
        assert_eq!(at_end("sudo git pu").command_name(), Some("git"));
    }

    #[test]
    fn quotes_escapes_and_unicode() {
        let info = at_end("cat 'my fi");
        assert_eq!(info.current.value, "my fi");
        assert_eq!(info.current.quote, Quote::Single);
        assert_eq!(info.current.range.start, 4);
        let info = at_end("cat my\\ fi");
        assert_eq!(info.current.value, "my fi");
        assert_eq!(info.current.quote, Quote::None);
        let info = at_end("echo \"a\\\"b");
        assert_eq!(info.current.value, "a\"b");
        let info = at_end("cd ñandú/日");
        assert_eq!(info.current.value, "ñandú/日");
        assert_eq!(info.current.range.end, "cd ñandú/日".len());
        // Cursor in the middle of a multibyte char is clamped to a boundary.
        let info = parse("cd é", 4);
        assert_eq!(info.current.value, "");
    }

    #[test]
    fn redirects_variables_and_comments() {
        assert_eq!(at_end("echo hi > ou").kind, TokenKind::Redirect);
        assert_eq!(at_end("cmd 2>er").kind, TokenKind::Redirect);
        let info = at_end("echo hi > out ");
        assert_eq!(info.kind, TokenKind::Argument);
        assert_eq!(info.args().len(), 1);
        let info = at_end("echo $HO");
        assert_eq!(info.kind, TokenKind::Variable);
        assert_eq!(info.variable, Some((6..8, false)));
        let info = at_end("echo \"${PA");
        assert_eq!(info.variable, Some((8..10, true)));
        assert_ne!(at_end("echo '$HO").kind, TokenKind::Variable);
        assert_ne!(at_end("echo ${HOME}/x").kind, TokenKind::Variable);
        assert!(at_end("ls # gi").command.is_none());
    }
}
