//! Command block header styles: what each style draws in place of a prompt row,
//! as a line of pieces measured in terminal cells. Every color comes from the
//! terminal theme. Painting lives in the view.
use std::path::Path;

use unicode_width::UnicodeWidthStr;

use crate::blocks::Style;

/// Theme colors a header is drawn with (`0xRRGGBB`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Theme {
    pub foreground: u32,
    pub background: u32,
    /// ANSI bright black.
    pub gray: u32,
    pub red: u32,
    pub green: u32,
    pub yellow: u32,
    pub blue: u32,
    pub magenta: u32,
    pub cyan: u32,
}

impl Theme {
    /// Secondary text.
    pub fn muted(&self) -> u32 {
        mix(self.foreground, self.background, 0.55)
    }

    /// Neutral segment background, just off the terminal background.
    pub fn surface(&self) -> u32 {
        mix(self.foreground, self.background, 0.14)
    }

    /// Separators and rules.
    pub fn line(&self) -> u32 {
        mix(self.foreground, self.background, 0.28)
    }

    /// Row tint for `color`.
    pub fn tint(&self, color: u32) -> u32 {
        mix(color, self.background, 0.22)
    }

    /// Readable text on `color`: the theme's background or foreground.
    pub fn on(&self, color: u32) -> u32 {
        let l = luminance(color);
        if (l - luminance(self.background)).abs() >= (l - luminance(self.foreground)).abs() {
            self.background
        } else {
            self.foreground
        }
    }

    fn status(&self, status: Status) -> u32 {
        match status {
            Status::Running => self.blue,
            Status::Ok => self.green,
            Status::Failed(_) => self.red,
        }
    }
}

/// `a` blended toward `b`, keeping `amount` of `a`.
pub fn mix(a: u32, b: u32, amount: f32) -> u32 {
    [16, 8, 0].into_iter().fold(0, |out, shift| {
        let x = ((a >> shift) & 0xff) as f32;
        let y = ((b >> shift) & 0xff) as f32;
        out | (((x * amount + y * (1. - amount)).round() as u32) << shift)
    })
}

fn luminance(c: u32) -> f32 {
    let channel = |shift: u32| ((c >> shift) & 0xff) as f32 / 255.;
    0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Running,
    Ok,
    Failed(i32),
}

/// Everything a header shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    /// Prompt number in this shell.
    pub seq: u64,
    /// Folder as prompts show it (`~/src`).
    pub dir: String,
    pub branch: Option<String>,
    pub command: String,
    pub ms: Option<u64>,
    pub status: Status,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    /// Points right / sits at the right end of a segment.
    Right,
    /// Points left / sits at the left end of a segment.
    Left,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Piece {
    Text {
        text: String,
        fg: u32,
        bg: Option<u32>,
        bold: bool,
    },
    /// Solid powerline arrow, one cell wide, over `behind` (or nothing).
    Arrow {
        dir: Dir,
        color: u32,
        behind: Option<u32>,
    },
    /// Thin powerline separator, one cell wide.
    Chevron {
        dir: Dir,
        color: u32,
        bg: Option<u32>,
    },
    /// Rounded end of a pill, one cell wide.
    Cap { dir: Dir, color: u32 },
    /// Diagonal end of a segment, one cell wide.
    Slant {
        dir: Dir,
        color: u32,
        behind: Option<u32>,
    },
    /// Thick vertical bar at the left of one cell.
    Bar { color: u32 },
}

impl Piece {
    pub fn cells(&self) -> usize {
        match self {
            Piece::Text { text, .. } => text.width(),
            _ => 1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filler {
    Dots(u32),
    Rule(u32),
}

/// A header row: `left` from column 0, `right` flush with the last column,
/// `filler` in between and `band` behind the whole row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub left: Vec<Piece>,
    pub right: Vec<Piece>,
    pub filler: Option<Filler>,
    pub band: Option<u32>,
    /// Index of the command in `left`.
    pub command: usize,
}

impl Line {
    fn new(left: Vec<Piece>, command: usize, right: Vec<Piece>) -> Self {
        Line {
            left,
            right,
            filler: None,
            band: None,
            command,
        }
    }

    fn filler(mut self, filler: Filler) -> Self {
        self.filler = Some(filler);
        self
    }

    /// Column where the command text starts.
    pub fn command_col(&self) -> usize {
        cells(&self.left[..self.command])
    }

    /// Drops the right side (and filler) when the row is too narrow for it.
    pub fn fit(mut self, cols: usize) -> Self {
        if cells(&self.left) + cells(&self.right) + 1 > cols {
            self.right.clear();
            self.filler = None;
        }
        self
    }
}

pub fn cells(pieces: &[Piece]) -> usize {
    pieces.iter().map(Piece::cells).sum()
}

fn seg(text: impl Into<String>, fg: u32, bg: Option<u32>, bold: bool) -> Piece {
    Piece::Text {
        text: text.into(),
        fg,
        bg,
        bold,
    }
}

fn t(text: impl Into<String>, fg: u32) -> Piece {
    seg(text, fg, None, false)
}

fn b(text: impl Into<String>, fg: u32) -> Piece {
    seg(text, fg, None, true)
}

fn duration(ms: u64) -> String {
    match ms {
        0..=59_999 => format!("{:.2}s", ms as f64 / 1000.),
        _ => format!("{}m {}s", ms / 60_000, ms % 60_000 / 1000),
    }
}

fn basename(dir: &str) -> &str {
    match dir.trim_end_matches('/').rsplit_once('/') {
        Some((_, name)) if !name.is_empty() => name,
        _ => dir,
    }
}

/// The header for `style`, or `None` when blocks are disabled.
pub fn line(style: Style, info: &Info, th: Theme) -> Option<Line> {
    let status = info.status;
    let st = th.status(status);
    let failed = matches!(status, Status::Failed(_));
    let icon = match status {
        Status::Running => "…".to_string(),
        Status::Ok => "✓".to_string(),
        Status::Failed(code) => format!("✗ {code}"),
    };
    let word = match status {
        Status::Running => "running".to_string(),
        Status::Ok => "ok".to_string(),
        Status::Failed(code) => format!("exit {code}"),
    };
    let took = info.ms.map(duration);
    let branch = info.branch.as_deref();
    let dir = info.dir.as_str();
    let fg = th.foreground;
    let muted = th.muted();
    let rule = th.line();
    let command = || b(info.command.clone(), fg);
    let prompt_color = if failed { th.red } else { th.green };

    Some(match style {
        Style::Disabled => return None,

        // ~/src main ❯ cargo build                          took 4.21s ✓
        Style::Lean => {
            let mut left = vec![b(dir, th.blue)];
            left.extend(branch.map(|br| t(format!(" {br}"), th.green)));
            left.push(b(" ❯ ", prompt_color));
            let at = left.len();
            left.push(command());
            let mut right: Vec<_> = took
                .iter()
                .map(|d| t(format!("took {d} "), th.yellow))
                .collect();
            right.push(t(format!("{icon} "), st));
            Line::new(left, at, right)
        }

        // ▌ ~/src › main ▶ cargo build ·········· ◀ 4.21s › ✓ ▐
        Style::Classic => {
            let bg = th.surface();
            let mut left = vec![seg(format!(" {dir} "), th.blue, Some(bg), true)];
            if let Some(br) = branch {
                left.push(Piece::Chevron {
                    dir: Dir::Right,
                    color: muted,
                    bg: Some(bg),
                });
                left.push(seg(format!(" {br} "), th.green, Some(bg), false));
            }
            left.push(Piece::Arrow {
                dir: Dir::Right,
                color: bg,
                behind: None,
            });
            left.push(t(" ", fg));
            let at = left.len();
            left.push(command());
            let mut right = vec![Piece::Arrow {
                dir: Dir::Left,
                color: bg,
                behind: None,
            }];
            if let Some(d) = &took {
                right.push(seg(format!(" {d} "), muted, Some(bg), false));
                right.push(Piece::Chevron {
                    dir: Dir::Left,
                    color: muted,
                    bg: Some(bg),
                });
            }
            right.push(seg(format!(" {icon} "), st, Some(bg), true));
            Line::new(left, at, right).filler(Filler::Dots(rule))
        }

        // [ ~/src ]▶[ main ]▶ cargo build ───── ◀[ 4.21s ]◀[ ✓ ]
        Style::Rainbow => segments(
            th,
            &[
                Some((dir.into(), th.blue)),
                branch.map(|br| (br.into(), th.green)),
            ],
            &[
                took.clone().map(|d| (d, th.yellow)),
                Some((icon.clone(), st)),
            ],
            command(),
        )
        .filler(Filler::Rule(rule)),

        // Same shape, cooler colors and no rule.
        Style::Powerline => segments(
            th,
            &[
                Some((dir.into(), th.magenta)),
                branch.map(|br| (br.into(), th.cyan)),
            ],
            &[took.clone().map(|d| (d, th.gray)), Some((icon.clone(), st))],
            command(),
        ),

        // telar · main  →  cargo build                       in 4.21s  ok
        Style::Trail => {
            let mut left = vec![b(basename(dir), th.cyan)];
            if let Some(br) = branch {
                left.push(t(" · ", muted));
                left.push(b(br, th.magenta));
            }
            left.push(t("  →  ", muted));
            let at = left.len();
            left.push(command());
            let mut right = Vec::new();
            if let Some(d) = &took {
                right.push(t("in ", muted));
                right.push(b(format!("{d}  "), th.yellow));
            }
            right.push(t(format!("{word} "), st));
            Line::new(left, at, right)
        }

        // (~/src) (main) cargo build                     (4.21s) (✓)
        Style::Capsule => {
            let mut left = pill(th, dir, th.blue);
            if let Some(br) = branch {
                left.push(t(" ", fg));
                left.extend(pill(th, br, th.green));
            }
            left.push(t(" ", fg));
            let at = left.len();
            left.push(command());
            let mut right = Vec::new();
            if let Some(d) = &took {
                right.extend(pill(th, d, th.yellow));
                right.push(t(" ", fg));
            }
            right.extend(pill(th, &icon, st));
            Line::new(left, at, right)
        }

        // #42  │ ✓     │   4.21s │ cargo build                ~/src (main)
        Style::Ledger => {
            let left = vec![
                t(format!("#{:<4}", info.seq), muted),
                t("│ ", rule),
                b(format!("{icon:<6}"), st),
                t("│ ", rule),
                t(
                    format!("{:>7} ", took.clone().unwrap_or_else(|| "—".into())),
                    th.yellow,
                ),
                t("│ ", rule),
                command(),
            ];
            let mut right = vec![t(dir, muted)];
            right.extend(branch.map(|br| t(format!(" ({br})"), th.green)));
            right.push(t(" ", fg));
            Line::new(left, 6, right)
        }

        // ┃ cargo build                         ~/src · main · 4.21s · ✓
        Style::Gutter => {
            let left = vec![Piece::Bar { color: st }, t(" ", fg), command()];
            let mut right = vec![t(dir, muted)];
            if let Some(br) = branch {
                right.push(t(" · ", rule));
                right.push(t(br, th.green));
            }
            if let Some(d) = &took {
                right.push(t(" · ", rule));
                right.push(t(d.clone(), th.yellow));
            }
            right.push(t(" · ", rule));
            right.push(b(format!("{icon} "), st));
            Line::new(left, 2, right)
        }

        // [ OK ] cargo build                          ~/src  main  4.21s
        Style::Tag => {
            let label = match status {
                Status::Running => " RUN  ",
                Status::Ok => "  OK  ",
                Status::Failed(_) => " FAIL ",
            };
            let left = vec![seg(label, th.on(st), Some(st), true), t(" ", fg), command()];
            let mut right = vec![t(dir, th.blue)];
            right.extend(branch.map(|br| t(format!("  {br}"), th.green)));
            right.extend(took.iter().map(|d| t(format!("  {d}"), muted)));
            right.push(t(" ", fg));
            Line::new(left, 2, right)
        }

        // cargo build                                           4.21s
        Style::Minimal => {
            let mut right = Vec::new();
            match status {
                Status::Ok => {}
                Status::Failed(_) => right.push(t(format!("{word} · "), th.red)),
                Status::Running => right.push(t(format!("{word} "), muted)),
            }
            right.extend(took.iter().map(|d| t(format!("{d} "), muted)));
            Line::new(vec![command()], 0, right)
        }

        // ┤ ~/src · main ├─ cargo build ───────────────── ┤ 4.21s ✓ ├
        Style::Bracket => {
            let mut left = vec![t("┤ ", rule), t(dir, th.blue)];
            left.extend(branch.map(|br| t(format!(" · {br}"), th.green)));
            left.push(t(" ├─ ", rule));
            let at = left.len();
            left.push(command());
            let mut right = vec![t("┤ ", rule)];
            right.extend(took.iter().map(|d| t(format!("{d} "), th.yellow)));
            right.push(b(icon.clone(), st));
            right.push(t(" ├", rule));
            Line::new(left, at, right).filler(Filler::Rule(rule))
        }

        // [ ✓ ]▶ cargo build                          ~/src  main  4.21s
        Style::Signal => {
            let left = vec![
                seg(format!(" {icon} "), th.on(st), Some(st), true),
                Piece::Arrow {
                    dir: Dir::Right,
                    color: st,
                    behind: None,
                },
                t(" ", fg),
                command(),
            ];
            let mut right = vec![t(dir, muted)];
            right.extend(branch.map(|br| t(format!("  {br}"), th.magenta)));
            right.extend(took.iter().map(|d| t(format!("  {d}"), muted)));
            right.push(t(" ", fg));
            Line::new(left, 3, right)
        }

        // [ ~/src ◤ main ◤ cargo build                     ◢ 4.21s ◢ ✓ ]
        Style::Slant => {
            let mut left = vec![seg(format!(" {dir} "), th.on(th.blue), Some(th.blue), true)];
            let mut last = th.blue;
            if let Some(br) = branch {
                left.push(Piece::Slant {
                    dir: Dir::Right,
                    color: th.blue,
                    behind: Some(th.cyan),
                });
                left.push(seg(format!(" {br} "), th.on(th.cyan), Some(th.cyan), false));
                last = th.cyan;
            }
            left.push(Piece::Slant {
                dir: Dir::Right,
                color: last,
                behind: None,
            });
            left.push(t(" ", fg));
            let at = left.len();
            left.push(command());
            let mut right = Vec::new();
            let mut prev = None;
            if let Some(d) = &took {
                right.push(Piece::Slant {
                    dir: Dir::Left,
                    color: th.yellow,
                    behind: None,
                });
                right.push(seg(
                    format!(" {d} "),
                    th.on(th.yellow),
                    Some(th.yellow),
                    false,
                ));
                prev = Some(th.yellow);
            }
            right.push(Piece::Slant {
                dir: Dir::Left,
                color: st,
                behind: prev,
            });
            right.push(seg(format!(" {icon} "), th.on(st), Some(st), true));
            Line::new(left, at, right)
        }

        // cargo build │ ~/src │ main │ 4.21s │ ✓
        Style::Pipe => {
            let mut left = vec![command(), t(" │ ", rule), t(dir, th.blue)];
            if let Some(br) = branch {
                left.push(t(" │ ", rule));
                left.push(t(br, th.green));
            }
            if let Some(d) = &took {
                left.push(t(" │ ", rule));
                left.push(t(d.clone(), th.yellow));
            }
            left.push(t(" │ ", rule));
            left.push(b(icon.clone(), st));
            Line::new(left, 0, Vec::new())
        }

        // ~ › src @main ❯ cargo build                             4.21s ✓
        Style::Path => {
            let parts: Vec<&str> = dir.split('/').filter(|p| !p.is_empty()).collect();
            let parts = if dir.starts_with('/') {
                std::iter::once("/").chain(parts).collect()
            } else {
                parts
            };
            let mut left = Vec::new();
            for (index, part) in parts.iter().enumerate() {
                if index > 0 {
                    left.push(t(" › ", muted));
                }
                if index + 1 == parts.len() {
                    left.push(b(*part, th.blue));
                } else {
                    left.push(t(*part, th.blue));
                }
            }
            left.extend(branch.map(|br| t(format!(" @{br}"), th.magenta)));
            left.push(b(" ❯ ", prompt_color));
            let at = left.len();
            left.push(command());
            let mut right: Vec<_> = took.iter().map(|d| t(format!("{d} "), muted)).collect();
            right.push(t(format!("{icon} "), st));
            Line::new(left, at, right)
        }

        // cargo build                    [~/src] [main] [4.21s] [✓]
        Style::Chip => {
            let bg = th.surface();
            let mut chips = vec![(dir.to_string(), th.blue)];
            chips.extend(branch.map(|br| (br.to_string(), th.green)));
            chips.extend(took.clone().map(|d| (d, th.yellow)));
            chips.push((icon.clone(), st));
            let mut right = Vec::new();
            for (index, (label, color)) in chips.into_iter().enumerate() {
                if index > 0 {
                    right.push(t(" ", fg));
                }
                right.push(seg(format!(" {label} "), color, Some(bg), false));
            }
            Line::new(vec![command()], 0, right)
        }

        // » cargo build                       ~/src on main  took 4.21s  ✓
        Style::Neon => {
            let left = vec![b("» ", th.magenta), b(info.command.clone(), th.cyan)];
            let mut right = vec![t(dir, th.magenta)];
            if let Some(br) = branch {
                right.push(t(" on ", muted));
                right.push(t(br, th.cyan));
            }
            if let Some(d) = &took {
                right.push(t("  took ", muted));
                right.push(b(d.clone(), th.magenta));
            }
            right.push(b(format!("  {icon} "), st));
            Line::new(left, 1, right)
        }

        // [~/src (main)]$ cargo build                        rc=0 4.21s
        Style::Retro => {
            let mut left = vec![t("[", muted), b(dir, th.green)];
            left.extend(branch.map(|br| t(format!(" ({br})"), th.yellow)));
            left.push(t("]", muted));
            left.push(b(if failed { "! " } else { "$ " }, prompt_color));
            let at = left.len();
            left.push(command());
            let rc = match status {
                Status::Running => "rc=…".to_string(),
                Status::Ok => "rc=0".to_string(),
                Status::Failed(code) => format!("rc={code}"),
            };
            let mut right = vec![t(format!("{rc} "), st)];
            right.extend(took.iter().map(|d| t(format!("{d} "), muted)));
            Line::new(left, at, right)
        }

        // ✓ cargo build  ~/src main                                 4.21s
        Style::Compact => {
            let mut left = vec![
                b(format!("{icon} "), st),
                command(),
                t(format!("  {dir}"), muted),
            ];
            left.extend(branch.map(|br| t(format!(" {br}"), th.green)));
            let right = took.iter().map(|d| t(format!("{d} "), muted)).collect();
            Line::new(left, 1, right)
        }

        // ▓▓ ✓ cargo build ▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓ ~/src · main · 4.21s ▓▓
        Style::Banner => {
            let left = vec![t(" ", fg), b(format!("{icon} "), st), command()];
            let mut right = vec![t(dir, muted)];
            right.extend(branch.map(|br| t(format!(" · {br}"), th.green)));
            right.extend(took.iter().map(|d| t(format!(" · {d}"), th.yellow)));
            right.push(t(" ", fg));
            let mut line = Line::new(left, 2, right);
            line.band = Some(th.tint(st));
            line
        }

        //  ~/src   main  cargo build                 4.21s
        Style::Glyph => {
            let mut left = vec![t(format!("{} ", nf::FOLDER), th.blue), b(dir, th.blue)];
            left.extend(branch.map(|br| t(format!("  {} {br}", nf::BRANCH), th.magenta)));
            left.push(b(format!("  {}  ", nf::CHEVRON), prompt_color));
            let at = left.len();
            left.push(command());
            let mut right: Vec<_> = took
                .iter()
                .map(|d| t(format!("{} {d}  ", nf::CLOCK), th.yellow))
                .collect();
            right.push(b(format!("{} ", status_glyph(status)), st));
            Line::new(left, at, right)
        }

        // [  ~/src ]▶[  main ]▶ cargo build ──── ◀[  4.21s ]◀[  ]
        Style::Badge => segments(
            th,
            &[
                Some((format!("{} {dir}", nf::FOLDER), th.blue)),
                branch.map(|br| (format!("{} {br}", nf::BRANCH), th.magenta)),
            ],
            &[
                took.clone()
                    .map(|d| (format!("{} {d}", nf::CLOCK), th.yellow)),
                Some((
                    match status {
                        Status::Failed(code) => format!("{} {code}", nf::CROSS),
                        _ => status_glyph(status).to_string(),
                    },
                    st,
                )),
            ],
            command(),
        )
        .filler(Filler::Dots(rule)),

        // ( ) cargo build                 ( ~/src) ( main) ( 4.21s)
        Style::Orbit => {
            let mut left = pill(th, status_glyph(status), st);
            left.push(t(" ", fg));
            let at = left.len();
            left.push(command());
            let mut right = pill(th, &format!("{} {dir}", nf::FOLDER), th.surface());
            if let Some(br) = branch {
                right.push(t(" ", fg));
                right.extend(pill(th, &format!("{} {br}", nf::BRANCH), th.surface()));
            }
            if let Some(d) = &took {
                right.push(t(" ", fg));
                right.extend(pill(th, &format!("{} {d}", nf::CLOCK), th.surface()));
            }
            Line::new(left, at, right)
        }

        //  │ cargo build                       ~/src ·  main ·  4.21s
        Style::Pulse => {
            let left = vec![
                Piece::Bar { color: st },
                b(format!(" {} ", nf::TERMINAL), st),
                t("│ ", rule),
                command(),
            ];
            let mut right = vec![t(format!("{} {dir}", nf::FOLDER), muted)];
            right.extend(branch.map(|br| t(format!(" · {} {br}", nf::BRANCH), th.green)));
            right.extend(
                took.iter()
                    .map(|d| t(format!(" · {} {d}", nf::CLOCK), th.yellow)),
            );
            right.push(b(format!("  {} ", status_glyph(status)), st));
            Line::new(left, 3, right)
        }
    })
}

impl Line {
    /// Colors the command like a shell highlighter (see [`highlight`]).
    pub fn highlight_command(mut self, th: Theme) -> Self {
        if let Some(Piece::Text { text, fg, bg, bold }) = self.left.get(self.command).cloned() {
            let colored = highlight(&text, fg, bg, bold, th);
            self.left.splice(self.command..=self.command, colored);
        }
        self
    }
}

/// Words that run the next word as a program (`sudo ls`).
const WRAPPERS: &[&str] = &[
    "sudo", "doas", "env", "time", "nohup", "exec", "command", "builtin", "nice",
];

/// Splits `command` into pieces colored like a shell highlighter: programs
/// green, flags magenta, quoted strings yellow, variables and assignments
/// cyan, operators gray, everything else in `base`. Joining the pieces gives
/// back `command` unchanged.
fn highlight(command: &str, base: u32, bg: Option<u32>, bold: bool, th: Theme) -> Vec<Piece> {
    let is_op = |c: char| matches!(c, '|' | '&' | ';' | '(' | ')' | '<' | '>');
    let chars: Vec<(usize, char)> = command.char_indices().collect();
    let end = |i: usize| chars.get(i).map_or(command.len(), |(at, _)| *at);
    let mut pieces: Vec<Piece> = Vec::new();
    let mut push = |text: &str, fg: u32| match pieces.last_mut() {
        Some(Piece::Text {
            text: last,
            fg: last_fg,
            ..
        }) if *last_fg == fg => last.push_str(text),
        _ => pieces.push(seg(text, fg, bg, bold)),
    };
    let mut program = true;
    let mut i = 0;
    while i < chars.len() {
        let start = i;
        let c = chars[i].1;
        let color = if c.is_whitespace() {
            while i < chars.len() && chars[i].1.is_whitespace() {
                i += 1;
            }
            base
        } else if is_op(c) {
            while i < chars.len() && is_op(chars[i].1) {
                i += 1;
            }
            let op = &command[end(start)..end(i)];
            // A redirect names a file next; anything else starts a new command.
            if !op.chars().all(|c| matches!(c, '<' | '>' | '&')) || op == "&&" || op == "&" {
                program = true;
            }
            th.gray
        } else {
            while i < chars.len() && !chars[i].1.is_whitespace() && !is_op(chars[i].1) {
                if let quote @ ('\'' | '"') = chars[i].1 {
                    i += 1;
                    while i < chars.len() && chars[i].1 != quote {
                        i += 1;
                    }
                }
                i += 1;
            }
            let i = i.min(chars.len());
            let word = &command[end(start)..end(i)];
            let assignment = word.split_once('=').is_some_and(|(name, _)| {
                !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_')
            });
            if c == '\'' || c == '"' {
                program = false;
                th.yellow
            } else if c == '$' {
                program = false;
                th.cyan
            } else if program && assignment {
                th.cyan
            } else if program {
                program = WRAPPERS.contains(&word);
                th.green
            } else if c == '-' {
                th.magenta
            } else {
                base
            }
        };
        i = i.min(chars.len());
        push(&command[end(start)..end(i)], color);
    }
    if pieces.is_empty() {
        pieces.push(seg(command, base, bg, bold));
    }
    pieces
}

/// Nerd Font icons (Font Awesome and Octicons sets).
mod nf {
    pub const FOLDER: &str = "\u{f07c}";
    pub const BRANCH: &str = "\u{f418}";
    pub const CLOCK: &str = "\u{f017}";
    pub const CHECK: &str = "\u{f00c}";
    pub const CROSS: &str = "\u{f00d}";
    pub const SPINNER: &str = "\u{f110}";
    pub const TERMINAL: &str = "\u{f489}";
    pub const CHEVRON: &str = "\u{f054}";
}

/// The Nerd Font icon for `status`.
fn status_glyph(status: Status) -> &'static str {
    match status {
        Status::Running => nf::SPINNER,
        Status::Ok => nf::CHECK,
        Status::Failed(_) => nf::CROSS,
    }
}

/// A rounded pill: `( label )` with `color` behind it.
fn pill(th: Theme, label: &str, color: u32) -> Vec<Piece> {
    vec![
        Piece::Cap {
            dir: Dir::Left,
            color,
        },
        seg(label, th.on(color), Some(color), true),
        Piece::Cap {
            dir: Dir::Right,
            color,
        },
    ]
}

type Segment = Option<(String, u32)>;

/// Solid segments joined by arrows: `left` then the command, `right` flush right.
fn segments(th: Theme, left: &[Segment], right: &[Segment], command: Piece) -> Line {
    let left_segs: Vec<_> = left.iter().flatten().collect();
    let right_segs: Vec<_> = right.iter().flatten().collect();
    let mut out_left = Vec::new();
    for (index, (label, bg)) in left_segs.iter().enumerate() {
        out_left.push(seg(format!(" {label} "), th.on(*bg), Some(*bg), true));
        out_left.push(Piece::Arrow {
            dir: Dir::Right,
            color: *bg,
            behind: left_segs.get(index + 1).map(|(_, next)| *next),
        });
    }
    out_left.push(t(" ", th.foreground));
    let at = out_left.len();
    out_left.push(command);
    let mut out_right = Vec::new();
    for (index, (label, bg)) in right_segs.iter().enumerate() {
        let behind = index
            .checked_sub(1)
            .and_then(|i| right_segs.get(i))
            .map(|(_, prev)| *prev);
        out_right.push(Piece::Arrow {
            dir: Dir::Left,
            color: *bg,
            behind,
        });
        out_right.push(seg(format!(" {label} "), th.on(*bg), Some(*bg), false));
    }
    Line::new(out_left, at, out_right)
}

/// The checked-out branch (or short commit) of the repository holding `dir`.
/// Reads `.git/HEAD` directly: no processes.
pub fn git_branch(dir: &Path) -> Option<String> {
    let dot_git = dir
        .ancestors()
        .map(|d| d.join(".git"))
        .find(|p| p.exists())?;
    let git_dir = if dot_git.is_dir() {
        dot_git
    } else {
        // Worktrees and submodules: `.git` is a file naming the real folder.
        let pointer = std::fs::read_to_string(&dot_git).ok()?;
        let target = pointer.strip_prefix("gitdir:")?.trim();
        dot_git.parent()?.join(target)
    };
    let head = std::fs::read_to_string(git_dir.join("HEAD")).ok()?;
    let head = head.trim();
    match head.strip_prefix("ref:") {
        Some(reference) => {
            let reference = reference.trim();
            Some(
                reference
                    .strip_prefix("refs/heads/")
                    .unwrap_or(reference)
                    .to_string(),
            )
        }
        None => Some(head.chars().take(7).collect()),
    }
}

/// Sample blocks for previews: one that passed, one that failed, one running.
pub fn samples() -> [Info; 3] {
    let info = |seq, command: &str, ms, status| Info {
        seq,
        dir: "~/src/telar".into(),
        branch: Some("main".into()),
        command: command.into(),
        ms,
        status,
    };
    [
        info(41, "cargo build --release", Some(4_210), Status::Ok),
        info(42, "cargo test", Some(9_800), Status::Failed(101)),
        info(43, "npm run dev", None, Status::Running),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    const THEME: Theme = Theme {
        foreground: 0xeeeeee,
        background: 0x101010,
        gray: 0x555555,
        red: 0xff0000,
        green: 0x00ff00,
        yellow: 0xffff00,
        blue: 0x0000ff,
        magenta: 0xff00ff,
        cyan: 0x00ffff,
    };

    fn info(status: Status) -> Info {
        Info {
            seq: 7,
            dir: "~/src".into(),
            branch: Some("master".into()),
            command: "ls".into(),
            ms: Some(5_000),
            status,
        }
    }

    fn plain(pieces: &[Piece]) -> String {
        pieces
            .iter()
            .map(|p| match p {
                Piece::Text { text, .. } => text.clone(),
                Piece::Arrow { .. } => "▶".into(),
                Piece::Chevron { .. } => "›".into(),
                Piece::Cap { .. } => "(".into(),
                Piece::Slant { .. } => "/".into(),
                Piece::Bar { .. } => "┃".into(),
            })
            .collect()
    }

    fn colors(line: &Line) -> Vec<u32> {
        let mut out: Vec<u32> = line.band.into_iter().collect();
        out.extend(line.filler.map(|f| match f {
            Filler::Dots(c) | Filler::Rule(c) => c,
        }));
        for piece in line.left.iter().chain(&line.right) {
            match *piece {
                Piece::Text { fg, bg, .. } => out.extend(std::iter::once(fg).chain(bg)),
                Piece::Arrow { color, behind, .. } | Piece::Slant { color, behind, .. } => {
                    out.extend(std::iter::once(color).chain(behind))
                }
                Piece::Chevron { color, bg, .. } => out.extend(std::iter::once(color).chain(bg)),
                Piece::Cap { color, .. } | Piece::Bar { color } => out.push(color),
            }
        }
        out
    }

    fn drawn() -> impl Iterator<Item = Style> {
        Style::ALL.into_iter().filter(|s| *s != Style::Disabled)
    }

    #[test]
    fn disabled_draws_nothing_and_there_are_twenty_styles() {
        assert_eq!(line(Style::Disabled, &info(Status::Ok), THEME), None);
        assert_eq!(drawn().count(), 24);
        assert_eq!(Style::ALL.iter().filter(|s| s.nerd_font()).count(), 4);
    }

    #[test]
    fn every_style_is_different_and_shows_the_command() {
        let mut seen: Vec<Line> = Vec::new();
        for style in drawn() {
            for status in [Status::Ok, Status::Failed(2), Status::Running] {
                let l = line(style, &info(status), THEME).unwrap();
                assert!(
                    matches!(&l.left[l.command], Piece::Text { text, .. } if text == "ls"),
                    "{style:?}"
                );
                if status == Status::Ok {
                    assert!(!seen.contains(&l), "{style:?} repeats another style");
                    seen.push(l);
                }
            }
        }
    }

    #[test]
    fn every_color_comes_from_the_theme() {
        let th = THEME;
        let mut allowed = vec![
            th.foreground,
            th.background,
            th.gray,
            th.red,
            th.green,
            th.yellow,
            th.blue,
            th.magenta,
            th.cyan,
            th.muted(),
            th.surface(),
            th.line(),
        ];
        allowed.extend([th.red, th.green, th.blue].map(|c| th.tint(c)));
        for style in drawn() {
            for status in [Status::Ok, Status::Failed(2), Status::Running] {
                let l = line(style, &info(status), th).unwrap();
                for color in colors(&l) {
                    assert!(allowed.contains(&color), "{style:?}: {color:06x}");
                }
            }
        }
    }

    #[test]
    fn text_on_segments_contrasts_in_light_and_dark_themes() {
        assert_eq!(THEME.on(0xffff00), THEME.background);
        assert_eq!(THEME.on(0x000080), THEME.foreground);
        let light = Theme {
            foreground: 0x202020,
            background: 0xfafafa,
            ..THEME
        };
        assert_eq!(light.on(0xffff00), light.foreground);
    }

    #[test]
    fn layouts_read_as_designed() {
        let ok = |s| line(s, &info(Status::Ok), THEME).unwrap();
        assert_eq!(plain(&ok(Style::Lean).left), "~/src master ❯ ls");
        assert_eq!(ok(Style::Lean).command_col(), 15);
        assert_eq!(plain(&ok(Style::Trail).left), "src · master  →  ls");
        assert_eq!(
            plain(&ok(Style::Pipe).left),
            "ls │ ~/src │ master │ 5.00s │ ✓"
        );
        assert_eq!(plain(&ok(Style::Path).left), "~ › src @master ❯ ls");
        assert!(plain(&ok(Style::Ledger).left).starts_with("#7   │ ✓"));
        let failed = line(Style::Tag, &info(Status::Failed(1)), THEME).unwrap();
        assert_eq!(plain(&failed.left), " FAIL  ls");
        let rainbow = line(Style::Rainbow, &info(Status::Failed(2)), THEME).unwrap();
        assert_eq!(
            rainbow.left[1],
            Piece::Arrow {
                dir: Dir::Right,
                color: THEME.blue,
                behind: Some(THEME.green)
            }
        );
    }

    #[test]
    fn commands_are_highlighted_like_a_shell() {
        let th = THEME;
        let spans = |cmd: &str| -> Vec<(String, u32)> {
            highlight(cmd, th.foreground, None, true, th)
                .into_iter()
                .map(|p| match p {
                    Piece::Text { text, fg, .. } => (text, fg),
                    other => panic!("{other:?}"),
                })
                .collect()
        };
        let s = |t: &str, c: u32| (t.to_string(), c);
        assert_eq!(
            spans("ls -la"),
            [
                s("ls", th.green),
                s(" ", th.foreground),
                s("-la", th.magenta)
            ]
        );
        assert_eq!(
            spans("FOO=1 sudo git commit -m 'a b' | grep $X > out"),
            [
                s("FOO=1", th.cyan),
                s(" ", th.foreground),
                s("sudo", th.green),
                s(" ", th.foreground),
                s("git", th.green),
                s(" commit ", th.foreground),
                s("-m", th.magenta),
                s(" ", th.foreground),
                s("'a b'", th.yellow),
                s(" ", th.foreground),
                s("|", th.gray),
                s(" ", th.foreground),
                s("grep", th.green),
                s(" ", th.foreground),
                s("$X", th.cyan),
                s(" ", th.foreground),
                s(">", th.gray),
                s(" out", th.foreground),
            ]
        );
        for cmd in ["", "echo \"unterminated", "a&&b;c", "ñandú -x"] {
            let joined: String = spans(cmd).into_iter().map(|(t, _)| t).collect();
            assert_eq!(joined, cmd);
        }
    }

    #[test]
    fn narrow_rows_drop_the_right_side() {
        let l = line(Style::Classic, &info(Status::Ok), THEME).unwrap();
        let needed = cells(&l.left) + cells(&l.right) + 1;
        assert!(!l.clone().fit(needed).right.is_empty());
        let fitted = l.fit(needed - 1);
        assert!(fitted.right.is_empty() && fitted.filler.is_none());
    }

    #[test]
    fn reads_the_branch_from_git_head() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path();
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(repo.join("a/b")).unwrap();
        std::fs::write(repo.join(".git/HEAD"), "ref: refs/heads/feat/x\n").unwrap();
        assert_eq!(git_branch(&repo.join("a/b")).as_deref(), Some("feat/x"));
        std::fs::write(repo.join(".git/HEAD"), "0123456789abcdef\n").unwrap();
        assert_eq!(git_branch(repo).as_deref(), Some("0123456"));

        let worktree = dir.path().join("wt");
        std::fs::create_dir_all(repo.join(".git/worktrees/wt")).unwrap();
        std::fs::create_dir_all(&worktree).unwrap();
        std::fs::write(worktree.join(".git"), "gitdir: ../.git/worktrees/wt\n").unwrap();
        std::fs::write(
            repo.join(".git/worktrees/wt/HEAD"),
            "ref: refs/heads/main\n",
        )
        .unwrap();
        assert_eq!(git_branch(&worktree).as_deref(), Some("main"));
    }
}
