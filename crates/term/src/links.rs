//! Links in terminal output: OSC 8 hyperlinks and plain `http(s)://` text.
//!
//! A link can span rows. TUIs hard-wrap long URLs themselves; an OSC 8 link keeps
//! its whole URI in every piece. A plain URL is followed across soft wraps
//! (`WRAPLINE`), the way the shell wrapped it.

use std::ops::Range;

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::Term;
use alacritty_terminal::term::cell::Flags;

/// Rows joined when following a soft-wrapped URL, either way from the click.
const MAX_WRAPPED_ROWS: i32 = 32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub url: String,
    /// Columns covered on each grid line, for underlining.
    pub spans: Vec<(Line, Range<usize>)>,
}

/// The link under `point`, if it is one that can be opened (`http` or `https`).
/// Other OSC 8 schemes (`file://`, custom ones) are not opened: `open` would
/// run whatever app they name, and the visible label can hide that.
pub fn link_at<T>(term: &Term<T>, point: Point) -> Option<Link> {
    if !in_grid(term, point) {
        return None;
    }
    if let Some(link) = term.grid()[point].hyperlink() {
        return openable(link.uri()).then(|| Link {
            url: link.uri().to_string(),
            spans: hyperlink_spans(term, point.line, &link),
        });
    }
    text_link_at(term, point)
}

fn in_grid<T>(term: &Term<T>, point: Point) -> bool {
    point.line >= term.topmost_line()
        && point.line <= term.bottommost_line()
        && point.column.0 < term.columns()
}

fn openable(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    (lower.starts_with("https://") || lower.starts_with("http://"))
        && url.len() > "https://".len()
        && !url.chars().any(|c| c.is_control() || c.is_whitespace())
}

/// Cells sharing the hyperlink near `line`: a TUI may split one link over rows.
fn hyperlink_spans<T>(
    term: &Term<T>,
    line: Line,
    link: &alacritty_terminal::term::cell::Hyperlink,
) -> Vec<(Line, Range<usize>)> {
    let top = (line - MAX_WRAPPED_ROWS).max(term.topmost_line());
    let bottom = (line + MAX_WRAPPED_ROWS).min(term.bottommost_line());
    let mut spans = Vec::new();
    let mut row = top;
    while row <= bottom {
        let mut col = 0;
        while col < term.columns() {
            let same = |c: usize| term.grid()[row][Column(c)].hyperlink().as_ref() == Some(link);
            if same(col) {
                let start = col;
                while col < term.columns() && same(col) {
                    col += 1;
                }
                spans.push((row, start..col));
            } else {
                col += 1;
            }
        }
        row += 1;
    }
    spans
}

/// A plain URL under `point`, joined across soft-wrapped rows.
fn text_link_at<T>(term: &Term<T>, point: Point) -> Option<Link> {
    let cols = term.columns();
    let wraps = |line: Line| {
        term.grid()[line][Column(cols - 1)]
            .flags
            .contains(Flags::WRAPLINE)
    };
    let mut first = point.line;
    while first > term.topmost_line() && point.line - first < MAX_WRAPPED_ROWS && wraps(first - 1) {
        first -= 1;
    }
    let mut last = point.line;
    while last < term.bottommost_line() && last - point.line < MAX_WRAPPED_ROWS && wraps(last) {
        last += 1;
    }
    let mut chars = Vec::new();
    let mut cells = Vec::new();
    let mut line = first;
    while line <= last {
        for col in 0..cols {
            chars.push(term.grid()[line][Column(col)].c);
            cells.push((line, col));
        }
        line += 1;
    }
    let index = cells
        .iter()
        .position(|cell| *cell == (point.line, point.column.0))?;
    let range = url_range(&chars, index)?;
    let mut spans: Vec<(Line, Range<usize>)> = Vec::new();
    for &(line, col) in &cells[range.clone()] {
        match spans.last_mut() {
            Some((l, r)) if *l == line => r.end = col + 1,
            _ => spans.push((line, col..col + 1)),
        }
    }
    Some(Link {
        url: chars[range].iter().collect(),
        spans,
    })
}

/// Characters a URL can hold (RFC 3986). Box drawing and other decoration a TUI
/// puts next to a URL ends it.
fn is_url_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || "-._~:/?#[]@!$&'()*+,;=%".contains(c)
}

/// The `http(s)://` URL in `chars` that covers `index`.
pub(crate) fn url_range(chars: &[char], index: usize) -> Option<Range<usize>> {
    if index >= chars.len() || !is_url_char(chars[index]) {
        return None;
    }
    let mut start = index;
    while start > 0 && is_url_char(chars[start - 1]) {
        start -= 1;
    }
    let mut end = index + 1;
    while end < chars.len() && is_url_char(chars[end]) {
        end += 1;
    }
    let token: String = chars[start..end].iter().collect();
    let lower = token.to_ascii_lowercase();
    // The URL may follow other text in the token (`(see:https://…`): use the
    // last scheme that begins at or before the hovered character.
    let offset = ["https://", "http://"]
        .iter()
        .flat_map(|scheme| lower.match_indices(scheme).map(|(i, _)| i))
        .filter(|i| start + i <= index)
        .max()?;
    let start = start + offset;
    // Sentence punctuation and closing brackets that the URL did not open.
    loop {
        let url = &chars[start..end];
        let &last = url.last()?;
        let unbalanced = |open: char, close: char| {
            last == close
                && url.iter().filter(|c| **c == open).count()
                    < url.iter().filter(|c| **c == close).count()
        };
        if ".,;:!?'".contains(last) || unbalanced('(', ')') || unbalanced('[', ']') {
            end -= 1;
        } else {
            break;
        }
    }
    let url: String = chars[start..end].iter().collect();
    (openable(&url) && index < end).then_some(start..end)
}

/// Every URL on a line of text, for tests and callers without a grid.
#[cfg(test)]
fn url_ranges(line: &str) -> Vec<Range<usize>> {
    let chars: Vec<char> = line.chars().collect();
    let mut out: Vec<Range<usize>> = Vec::new();
    for i in 0..chars.len() {
        if out.last().is_some_and(|r| r.contains(&i)) {
            continue;
        }
        if let Some(r) = url_range(&chars, i) {
            out.push(r);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(line: &str, col: usize) -> Option<String> {
        let chars: Vec<char> = line.chars().collect();
        url_range(&chars, col).map(|r| chars[r].iter().collect())
    }

    #[test]
    fn urls_end_at_punctuation_and_decoration() {
        assert_eq!(
            url("See https://example.com/a.", 8).as_deref(),
            Some("https://example.com/a")
        );
        assert_eq!(
            url("│https://example.com│", 5).as_deref(),
            Some("https://example.com")
        );
        assert_eq!(
            url("(https://en.wikipedia.org/wiki/Rust_(lang))", 3).as_deref(),
            Some("https://en.wikipedia.org/wiki/Rust_(lang)")
        );
        assert_eq!(
            url("link:https://x.dev/p?q=1", 2),
            None,
            "text before the scheme is not the link"
        );
        assert_eq!(
            url("link:https://x.dev/p?q=1", 9).as_deref(),
            Some("https://x.dev/p?q=1")
        );
        assert_eq!(url("run server.js", 5), None);
        assert_eq!(url("https://", 2), None);
    }

    #[test]
    fn every_url_on_a_line_is_found() {
        assert_eq!(
            url_ranges("a https://a.dev b http://b.dev."),
            vec![2..15, 18..30]
        );
    }

    fn term(cols: usize, bytes: &str) -> Term<alacritty_terminal::event::VoidListener> {
        use alacritty_terminal::term::test::TermSize;
        let mut t = Term::new(
            alacritty_terminal::term::Config::default(),
            &TermSize::new(cols, 6),
            alacritty_terminal::event::VoidListener,
        );
        let mut parser: alacritty_terminal::vte::ansi::Processor =
            alacritty_terminal::vte::ansi::Processor::new();
        parser.advance(&mut t, bytes.as_bytes());
        t
    }

    fn at(line: i32, col: usize) -> Point {
        Point::new(Line(line), Column(col))
    }

    #[test]
    fn soft_wrapped_urls_open_whole_from_any_row() {
        // 10 columns: the URL wraps onto the second row.
        let t = term(10, "go https://ab.dev/xy ok");
        let expected = Some("https://ab.dev/xy".to_string());
        assert_eq!(link_at(&t, at(0, 5)).map(|l| l.url), expected);
        let link = link_at(&t, at(1, 2)).unwrap();
        assert_eq!(Some(link.url), expected);
        assert_eq!(link.spans, vec![(Line(0), 3..10), (Line(1), 0..10)]);
        assert_eq!(link_at(&t, at(0, 1)), None);
    }

    #[test]
    fn hyperlinks_split_by_a_tui_open_their_full_uri() {
        // A TUI hard-wraps the label and repeats the OSC 8 link on each row.
        let open = "\x1b]8;id=1;https://example.com/very/long\x1b\\";
        let close = "\x1b]8;;\x1b\\";
        let t = term(
            20,
            &format!("  {open}example.com/{close}\r\n  {open}very/long{close} done"),
        );
        let link = link_at(&t, at(1, 4)).unwrap();
        assert_eq!(link.url, "https://example.com/very/long");
        assert_eq!(link.spans, vec![(Line(0), 2..14), (Line(1), 2..11)]);
        assert_eq!(link_at(&t, at(1, 13)), None);
    }

    #[test]
    fn non_web_hyperlinks_do_not_open() {
        let t = term(20, "\x1b]8;;file:///etc/hosts\x1b\\hosts\x1b]8;;\x1b\\");
        assert_eq!(link_at(&t, at(0, 1)), None);
    }

    #[test]
    fn only_web_links_open() {
        assert!(openable("https://example.com"));
        assert!(openable("HTTP://example.com"));
        assert!(!openable("file:///Applications/Calculator.app"));
        assert!(!openable("x-custom://run"));
        assert!(!openable("https://bad url"));
    }
}
