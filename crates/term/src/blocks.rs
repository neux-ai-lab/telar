//! Command blocks: finds the `telar://prompt` links that the shell integration
//! wraps each prompt in, and decides how every grid row is drawn.
//!
//! A prompt link describes the command that finished *before* that prompt, so
//! a block's result (exit status, duration) comes from the next prompt down.
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::Term;
use alacritty_terminal::term::cell::Flags;
use serde::{Deserialize, Serialize};

const PROMPT: &str = "telar://prompt?";
const RIGHT_PROMPT: &str = "telar://rprompt";
/// How far below the visible rows to look for the prompt that ends a block.
const RESULT_SEARCH: i32 = 5_000;

/// Visual treatment for command block headers. `Disabled` leaves the shell's
/// own prompt (Starship, Powerlevel10k, ...) on screen untouched.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Style {
    #[default]
    #[serde(alias = "auto")]
    Disabled,
    Lean,
    Classic,
    Rainbow,
    Powerline,
    #[serde(alias = "starship")]
    Trail,
    #[serde(alias = "powerlevel10k")]
    Capsule,
    Ledger,
    Gutter,
    Tag,
    Minimal,
    Bracket,
    Signal,
    Slant,
    Pipe,
    Path,
    Chip,
    Neon,
    Retro,
    Compact,
    Banner,
    Glyph,
    Badge,
    Orbit,
    Pulse,
}

impl Style {
    /// Every style, in the order settings list them.
    pub const ALL: [Style; 25] = [
        Style::Disabled,
        Style::Lean,
        Style::Classic,
        Style::Rainbow,
        Style::Powerline,
        Style::Trail,
        Style::Capsule,
        Style::Ledger,
        Style::Gutter,
        Style::Tag,
        Style::Minimal,
        Style::Bracket,
        Style::Signal,
        Style::Slant,
        Style::Pipe,
        Style::Path,
        Style::Chip,
        Style::Neon,
        Style::Retro,
        Style::Compact,
        Style::Banner,
        Style::Glyph,
        Style::Badge,
        Style::Orbit,
        Style::Pulse,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Style::Disabled => "Disabled",
            Style::Lean => "Lean",
            Style::Classic => "Classic",
            Style::Rainbow => "Rainbow",
            Style::Powerline => "Powerline",
            Style::Trail => "Trail",
            Style::Capsule => "Capsule",
            Style::Ledger => "Ledger",
            Style::Gutter => "Gutter",
            Style::Tag => "Tag",
            Style::Minimal => "Minimal",
            Style::Bracket => "Bracket",
            Style::Signal => "Signal",
            Style::Slant => "Slant",
            Style::Pipe => "Pipe",
            Style::Path => "Path",
            Style::Chip => "Chip",
            Style::Neon => "Neon",
            Style::Retro => "Retro",
            Style::Compact => "Compact",
            Style::Banner => "Banner",
            Style::Glyph => "Glyph",
            Style::Badge => "Badge",
            Style::Orbit => "Orbit",
            Style::Pulse => "Pulse",
        }
    }

    /// Draws Nerd Font icons: needs a patched font to look right.
    pub fn nerd_font(self) -> bool {
        matches!(
            self,
            Style::Glyph | Style::Badge | Style::Orbit | Style::Pulse
        )
    }
}

/// What a prompt link says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Prompt {
    pub seq: u64,
    /// Exit status of the previous command.
    pub exit: Option<i32>,
    /// Duration of the previous command in milliseconds, when the shell knows it.
    pub ms: Option<u64>,
    /// Directory the next command runs in.
    pub cwd: Option<String>,
}

impl Prompt {
    pub fn parse(uri: &str) -> Option<Self> {
        let query = uri.strip_prefix(PROMPT)?;
        let mut prompt = Prompt::default();
        for pair in query.split('&') {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            match key {
                "seq" => prompt.seq = value.parse().ok()?,
                "exit" => prompt.exit = value.parse().ok(),
                "ms" => prompt.ms = value.parse().ok(),
                "cwd" if !value.is_empty() => prompt.cwd = Some(percent_decode(value)),
                _ => {}
            }
        }
        Some(prompt)
    }
}

/// How one grid row is drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    /// Ordinary output, drawn as is.
    Plain,
    /// Part of a prompt with nothing typed on it: drawn empty.
    Hidden,
    /// The prompt row of a command: drawn as the block header.
    Header(Header),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    /// Sequence number of the prompt this header replaces.
    pub seq: u64,
    pub command: String,
    /// Grid column where the command starts behind the replaced shell prompt.
    pub command_start: usize,
    pub cwd: Option<String>,
    /// `None` while the command is still running (no later prompt yet).
    pub result: Option<BlockResult>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockResult {
    pub exit: Option<i32>,
    pub ms: Option<u64>,
}

/// Classifies the rows `top..=bottom` (grid lines; negative ones are history).
pub fn layout<T>(term: &Term<T>, top: Line, bottom: Line) -> Vec<Row> {
    let grid = term.grid();
    let last = grid.bottommost_line();
    let first = grid.topmost_line();
    let top = top.max(first);
    let bottom = bottom.min(last);
    if top > bottom {
        return Vec::new();
    }
    // The result of the lowest visible block lives in the next prompt below.
    let mut next = (bottom.0 + 1..=last.0.min(bottom.0 + RESULT_SEARCH))
        .find_map(|line| scan_row(term, Line(line)).prompt);
    let mut rows = vec![Row::Plain; (bottom.0 - top.0 + 1) as usize];
    // Walk up so every prompt already knows the prompt that follows it.
    for line in (top.0..=bottom.0).rev() {
        let scan = scan_row(term, Line(line));
        let Some(prompt) = scan.prompt else {
            continue;
        };
        let row = &mut rows[(line - top.0) as usize];
        // Output without a final newline shares the row with the prompt (bash
        // does not move it): keep the row as is so that output stays visible.
        *row = if scan.output_before {
            Row::Plain
        } else if scan.command.is_empty() {
            Row::Hidden
        } else {
            Row::Header(Header {
                seq: prompt.seq,
                command: scan.command,
                command_start: scan.command_start,
                cwd: prompt.cwd.clone(),
                result: next
                    .as_ref()
                    .filter(|n| n.seq != prompt.seq)
                    .map(|n| BlockResult {
                        exit: n.exit,
                        ms: n.ms,
                    }),
            })
        };
        next = Some(prompt);
    }
    rows
}

struct RowScan {
    prompt: Option<Prompt>,
    /// Text after the prompt on this row, without the right prompt.
    command: String,
    command_start: usize,
    /// Whether output precedes the prompt on this row.
    output_before: bool,
}

fn scan_row<T>(term: &Term<T>, line: Line) -> RowScan {
    let row = &term.grid()[line];
    let mut prompt = None;
    let mut command = String::new();
    let mut command_start = 0;
    let mut output_before = false;
    for col in 0..term.columns() {
        let cell = &row[Column(col)];
        if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
            continue;
        }
        match cell.hyperlink() {
            Some(link) if link.uri().starts_with(PROMPT) => {
                prompt = Prompt::parse(link.uri());
                command_start += if cell.flags.contains(Flags::WIDE_CHAR) {
                    2
                } else {
                    1
                };
            }
            Some(link) if link.uri().starts_with(RIGHT_PROMPT) => {}
            _ if prompt.is_some() => command.push(cell.c),
            _ => output_before |= cell.c != ' ',
        }
    }
    RowScan {
        output_before: output_before && prompt.is_some(),
        prompt,
        command: command.trim().to_string(),
        command_start,
    }
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok());
        match (bytes[i], hex.and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(byte)) => {
                out.push(byte);
                i += 3;
            }
            (byte, _) => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::index::{Point as GridPoint, Side};
    use alacritty_terminal::selection::{Selection, SelectionType};
    use alacritty_terminal::term::Config;
    use alacritty_terminal::term::test::TermSize;
    use alacritty_terminal::vte::ansi::Processor;

    fn term(columns: usize, lines: usize, bytes: &str) -> Term<VoidListener> {
        let mut term = Term::new(
            Config::default(),
            &TermSize::new(columns, lines),
            VoidListener,
        );
        let mut parser: Processor = Processor::new();
        parser.advance(&mut term, bytes.as_bytes());
        term
    }

    fn prompt(seq: u64, exit: i32, ms: &str) -> String {
        format!(
            "\x1b]8;;telar://prompt?seq={seq}&exit={exit}&ms={ms}&cwd=/tmp/a%20b\x07~ % \x1b]8;;\x07"
        )
    }

    fn header(seq: u64, command: &str, exit: i32, ms: Option<u64>) -> Row {
        Row::Header(Header {
            seq,
            command: command.into(),
            command_start: 4,
            cwd: Some("/tmp/a b".into()),
            result: Some(BlockResult {
                exit: Some(exit),
                ms,
            }),
        })
    }

    #[test]
    fn parses_prompt_links() {
        let p = Prompt::parse("telar://prompt?seq=3&exit=1&ms=42&cwd=/tmp/a%20b%3Bc").unwrap();
        assert_eq!(
            p,
            Prompt {
                seq: 3,
                exit: Some(1),
                ms: Some(42),
                cwd: Some("/tmp/a b;c".into()),
            }
        );
        let p = Prompt::parse("telar://prompt?seq=1&exit=0&ms=&cwd=/M%C3%BAsica").unwrap();
        assert_eq!((p.ms, p.cwd.as_deref()), (None, Some("/Música")));
        assert!(Prompt::parse("https://example.com").is_none());
        assert!(Prompt::parse("telar://prompt?seq=x").is_none());
    }

    #[test]
    fn disabled_is_the_default_style_and_reads_the_old_auto_value() {
        assert_eq!(Style::default(), Style::Disabled);
        let style: Style = serde_json::from_str(r#""auto""#).unwrap();
        assert_eq!(style, Style::Disabled);
        // Renamed styles keep reading their old names.
        let style: Style = serde_json::from_str(r#""powerlevel10k""#).unwrap();
        assert_eq!(style, Style::Capsule);
        let style: Style = serde_json::from_str(r#""starship""#).unwrap();
        assert_eq!(style, Style::Trail);
        // Links from older shell scripts may still carry a style; it is ignored.
        let p = Prompt::parse("telar://prompt?seq=8&exit=0&ms=4&cwd=%2Ftmp&style=starship");
        assert_eq!(p.map(|p| p.seq), Some(8));
    }

    #[test]
    fn starship_color_segments_still_produce_command_blocks() {
        let starship_prompt = concat!(
            "\x1b]8;;telar://prompt?seq=1&exit=0&ms=15&cwd=%2Ftmp\x07",
            "\x1b[38;2;243;139;168m",
            "\x1b[48;2;243;139;168;38;2;17;17;27m kev",
            "\x1b[48;2;250;179;135;38;2;243;139;168m",
            "\x1b[38;2;17;17;27m ~/project",
            "\x1b[0m❯ \x1b]8;;\x07",
            "git status\r\n",
            "\x1b]8;;telar://prompt?seq=2&exit=0&ms=20&cwd=%2Ftmp\x07",
            "❯ \x1b]8;;\x07"
        );
        let t = term(80, 5, starship_prompt);
        let rows = layout(&t, Line(0), Line(4));
        let Row::Header(header) = &rows[0] else {
            panic!("Starship prompt did not produce a command block: {rows:?}");
        };
        assert_eq!(header.command, "git status");
    }

    #[test]
    fn prompts_become_headers_with_the_next_prompts_result() {
        let bytes = format!(
            "{}ls\r\nfile1\r\n{}false\r\n{}",
            prompt(1, 0, ""),
            prompt(2, 0, "12"),
            prompt(3, 1, "3")
        );
        let t = term(40, 6, &bytes);
        let rows = layout(&t, Line(0), Line(5));
        assert_eq!(rows[0], header(1, "ls", 0, Some(12)));
        assert_eq!(rows[1], Row::Plain);
        assert_eq!(rows[2], header(2, "false", 1, Some(3)));
        // The live prompt has nothing typed yet.
        assert_eq!(rows[3], Row::Hidden);
        assert_eq!(rows[4], Row::Plain);
    }

    #[test]
    fn selecting_header_command_columns_copies_only_the_command() {
        let t = term(
            40,
            5,
            &format!("{}ls\r\n{}", prompt(1, 0, ""), prompt(2, 0, "")),
        );
        let rows = layout(&t, Line(0), Line(4));
        let Row::Header(header) = &rows[0] else {
            panic!("expected a command header")
        };
        assert_eq!(header.command, "ls");
        assert_eq!(header.command_start, 4);
        let command_start = header.command_start;

        let mut t = t;
        let mut selection = Selection::new(
            SelectionType::Simple,
            GridPoint::new(Line(0), Column(command_start)),
            Side::Left,
        );
        selection.update(
            GridPoint::new(Line(0), Column(command_start + 1)),
            Side::Right,
        );
        t.selection = Some(selection);
        assert_eq!(t.selection_to_string().as_deref(), Some("ls"));
    }

    #[test]
    fn a_running_command_has_no_result_yet() {
        let t = term(40, 4, &format!("{}sleep 30\r\nworking", prompt(1, 0, "")));
        let rows = layout(&t, Line(0), Line(3));
        assert_eq!(
            rows[0],
            Row::Header(Header {
                seq: 1,
                command: "sleep 30".into(),
                command_start: 4,
                cwd: Some("/tmp/a b".into()),
                result: None,
            })
        );
    }

    #[test]
    fn multi_line_prompts_keep_only_the_command_row() {
        let two_lines =
            "\x1b]8;;telar://prompt?seq=1&exit=0&ms=&cwd=/tmp\x07~/project main\r\n❯ \x1b]8;;\x07";
        let t = term(
            40,
            4,
            &format!("{two_lines}ls\r\nout\r\n{}", prompt(2, 0, "5")),
        );
        let rows = layout(&t, Line(0), Line(3));
        assert_eq!(rows[0], Row::Hidden);
        assert!(
            matches!(&rows[1], Row::Header(h) if h.command == "ls"),
            "{rows:?}"
        );
        assert_eq!(rows[2], Row::Plain);
    }

    #[test]
    fn the_right_prompt_is_not_part_of_the_command() {
        let rprompt = "\x1b[30G\x1b]8;;telar://rprompt\x0710:42\x1b]8;;\x07\x1b[6G";
        let t = term(
            40,
            3,
            &format!("{}{rprompt}git status\r\n", prompt(1, 0, "")),
        );
        let rows = layout(&t, Line(0), Line(2));
        assert!(
            matches!(&rows[0], Row::Header(h) if h.command == "git status"),
            "{rows:?}"
        );
    }

    #[test]
    fn the_result_can_be_below_the_visible_rows() {
        let bytes = format!(
            "{}ls\r\n1\r\n2\r\n3\r\n{}",
            prompt(1, 0, ""),
            prompt(2, 2, "7")
        );
        let t = term(40, 6, &bytes);
        let rows = layout(&t, Line(0), Line(1));
        assert_eq!(rows[0], header(1, "ls", 2, Some(7)));
    }

    #[test]
    fn a_redrawn_prompt_is_not_its_own_result() {
        // The same prompt drawn twice (for example after Ctrl-C without a new
        // prompt hook) describes the command before both, not the typed one.
        let t = term(
            40,
            3,
            &format!("{}typo\r\n{}", prompt(1, 0, ""), prompt(1, 0, "")),
        );
        let rows = layout(&t, Line(0), Line(2));
        assert!(
            matches!(&rows[0], Row::Header(h) if h.result.is_none()),
            "{rows:?}"
        );
    }

    #[test]
    fn output_left_on_the_prompt_row_stays_visible() {
        // bash does not move the prompt to a new line after `printf foo`.
        let t = term(40, 3, &format!("foo{}ls\r\n", prompt(1, 0, "")));
        assert_eq!(layout(&t, Line(0), Line(2))[0], Row::Plain);
        let t = term(40, 3, &format!("foo{}", prompt(1, 0, "")));
        assert_eq!(layout(&t, Line(0), Line(2))[0], Row::Plain);
    }

    #[test]
    fn output_without_links_stays_plain() {
        let t = term(40, 3, "user@host ~ % ls\r\nfile\r\n");
        assert!(
            layout(&t, Line(0), Line(2))
                .iter()
                .all(|r| *r == Row::Plain)
        );
    }
}
