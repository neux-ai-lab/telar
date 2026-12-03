//! Quoting of completion values so the inserted text means the value to the shell.
use crate::parse::Quote;

/// Renders `value` as shell source in the quote style the user started the word with.
/// `open` leaves a quoted word unterminated (a directory the user will keep typing into).
pub fn quote(value: &str, style: Quote, open: bool) -> String {
    match style {
        Quote::None => escape(value),
        Quote::Single => {
            let mut out = String::with_capacity(value.len() + 2);
            out.push('\'');
            out.push_str(&value.replace('\'', "'\\''"));
            if !open {
                out.push('\'');
            }
            out
        }
        Quote::Double => {
            let mut out = String::with_capacity(value.len() + 2);
            out.push('"');
            for ch in value.chars() {
                if matches!(ch, '"' | '\\' | '$' | '`') {
                    out.push('\\');
                }
                out.push(ch);
            }
            if !open {
                out.push('"');
            }
            out
        }
    }
}

/// Backslash-escapes shell metacharacters; a leading `~` stays expandable.
pub fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for (i, ch) in value.chars().enumerate() {
        let special = matches!(
            ch,
            ' ' | '\t'
                | '\''
                | '"'
                | '\\'
                | '$'
                | '`'
                | '!'
                | '&'
                | '|'
                | ';'
                | '<'
                | '>'
                | '('
                | ')'
                | '['
                | ']'
                | '{'
                | '}'
                | '*'
                | '?'
                | '#'
        ) || (ch == '~' && i > 0);
        if special {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting_round_trips_through_shell_words() {
        for value in ["plain", "my file", "it's", "a\"b$c", "~/x y", "[x]*"] {
            for style in [Quote::None, Quote::Single, Quote::Double] {
                let source = quote(value, style, false);
                assert_eq!(
                    shell_words::split(&source).unwrap(),
                    vec![value.to_string()],
                    "{style:?} {source}"
                );
            }
        }
        assert_eq!(quote("dir/", Quote::Single, true), "'dir/");
        assert_eq!(escape("~/a b"), "~/a\\ b");
    }
}
