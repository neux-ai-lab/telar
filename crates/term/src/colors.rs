//! Telar palette (dark, inspired by Catppuccin Mocha) + xterm 256 colors.

use alacritty_terminal::term::color::{COUNT, Colors};
use alacritty_terminal::vte::ansi::{Color, NamedColor, Rgb};
use gpui::{Hsla, Rgba};

pub const BACKGROUND: u32 = 0x1e1e2e;
pub const FOREGROUND: u32 = 0xcdd6f4;
pub const CURSOR: u32 = 0xf5e0dc;
pub const SELECTION: u32 = 0x45475a;

const ANSI: [u32; 16] = [
    0x45475a, 0xf38ba8, 0xa6e3a1, 0xf9e2af, 0x89b4fa, 0xf5c2e7, 0x94e2d5, 0xbac2de, //
    0x585b70, 0xf38ba8, 0xa6e3a1, 0xf9e2af, 0x89b4fa, 0xf5c2e7, 0x94e2d5, 0xa6adc8,
];

pub struct Palette {
    table: [Rgb; COUNT],
    /// Selection background / foreground (fg None = keep cell color).
    pub selection_bg: Rgb,
    pub selection_fg: Option<Rgb>,
    /// Text color under a block cursor (None = background).
    pub cursor_text: Option<Rgb>,
}

fn hex(c: u32) -> Rgb {
    Rgb {
        r: (c >> 16) as u8,
        g: (c >> 8) as u8,
        b: c as u8,
    }
}

pub fn to_hsla(c: Rgb) -> Hsla {
    Rgba {
        r: c.r as f32 / 255.0,
        g: c.g as f32 / 255.0,
        b: c.b as f32 / 255.0,
        a: 1.0,
    }
    .into()
}

pub fn hsla(c: u32) -> Hsla {
    to_hsla(hex(c))
}

impl Default for Palette {
    fn default() -> Self {
        let mut table = [Rgb::default(); COUNT];
        for (i, c) in ANSI.iter().enumerate() {
            table[i] = hex(*c);
        }
        // 6x6x6 cube
        let level = |v: u8| if v == 0 { 0 } else { v * 40 + 55 };
        for r in 0..6u8 {
            for g in 0..6u8 {
                for b in 0..6u8 {
                    let i = 16 + 36 * r as usize + 6 * g as usize + b as usize;
                    table[i] = Rgb {
                        r: level(r),
                        g: level(g),
                        b: level(b),
                    };
                }
            }
        }
        for i in 0..24u8 {
            let v = 8 + i * 10;
            table[232 + i as usize] = Rgb { r: v, g: v, b: v };
        }
        table[NamedColor::Foreground as usize] = hex(FOREGROUND);
        table[NamedColor::Background as usize] = hex(BACKGROUND);
        table[NamedColor::Cursor as usize] = hex(CURSOR);
        for i in 0..8 {
            table[NamedColor::DimBlack as usize + i] = dim(table[i]);
        }
        table[NamedColor::BrightForeground as usize] = hex(FOREGROUND);
        table[NamedColor::DimForeground as usize] = dim(hex(FOREGROUND));
        Self {
            table,
            selection_bg: hex(SELECTION),
            selection_fg: None,
            cursor_text: None,
        }
    }
}

fn rgb(c: telarterm_config::Rgb) -> Rgb {
    Rgb {
        r: c.0,
        g: c.1,
        b: c.2,
    }
}

impl Palette {
    /// Palette from the user's Ghostty colors (theme + overrides).
    pub fn from_config(cfg: &telarterm_config::Config) -> Self {
        let mut p = Self::default();
        for (i, c) in cfg.palette.iter().enumerate() {
            if let Some(c) = c {
                p.table[i] = rgb(*c);
            }
        }
        let fg = rgb(cfg.foreground);
        let bg = rgb(cfg.background);
        p.table[NamedColor::Foreground as usize] = fg;
        p.table[NamedColor::Background as usize] = bg;
        p.table[NamedColor::BrightForeground as usize] = fg;
        p.table[NamedColor::DimForeground as usize] = dim(fg);
        p.table[NamedColor::Cursor as usize] = cfg.cursor_color.map(rgb).unwrap_or(fg);
        for i in 0..8 {
            p.table[NamedColor::DimBlack as usize + i] = dim(p.table[i]);
        }
        p.selection_bg = cfg.selection_background.map(rgb).unwrap_or_else(|| {
            let m = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * 0.25) as u8;
            Rgb {
                r: m(bg.r, fg.r),
                g: m(bg.g, fg.g),
                b: m(bg.b, fg.b),
            }
        });
        p.selection_fg = cfg.selection_foreground.map(rgb);
        p.cursor_text = cfg.cursor_text.map(rgb);
        p
    }
}

fn dim(c: Rgb) -> Rgb {
    Rgb {
        r: (c.r as f32 * 0.66) as u8,
        g: (c.g as f32 * 0.66) as u8,
        b: (c.b as f32 * 0.66) as u8,
    }
}

impl Palette {
    /// Resolve a cell color, honoring runtime overrides set by programs (OSC 4/10/11).
    pub fn resolve(&self, color: Color, overrides: &Colors) -> Rgb {
        match color {
            Color::Spec(rgb) => rgb,
            Color::Named(n) => overrides[n as usize].unwrap_or(self.table[n as usize]),
            Color::Indexed(i) => overrides[i as usize].unwrap_or(self.table[i as usize]),
        }
    }

    pub(crate) fn resolve_index(&self, index: usize, overrides: &Colors) -> Option<Rgb> {
        self.table
            .get(index)
            .map(|color| overrides[index].unwrap_or(*color))
    }

    pub fn background(&self) -> Rgb {
        self.table[NamedColor::Background as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_queries_keep_named_indices_above_255() {
        let palette = Palette::default();
        let mut colors = Colors::default();
        let foreground = NamedColor::Foreground as usize;
        let background = NamedColor::Background as usize;
        assert!(foreground > 255);
        assert_eq!(
            palette.resolve_index(foreground, &colors),
            Some(hex(FOREGROUND))
        );
        assert_eq!(
            palette.resolve_index(background, &colors),
            Some(hex(BACKGROUND))
        );
        colors[foreground] = Some(hex(0x123456));
        assert_eq!(
            palette.resolve_index(foreground, &colors),
            Some(hex(0x123456))
        );
        assert_eq!(palette.resolve_index(COUNT, &colors), None);
    }
}
