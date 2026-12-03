//! UI palette (Ghostty ANSI colors under the Telar design tokens) and icon paths.

use std::sync::OnceLock;

use gpui::{Hsla, rgb};
use telarterm_config::{Config, UiPalette};

static PALETTE: OnceLock<UiPalette> = OnceLock::new();
static MONO: OnceLock<String> = OnceLock::new();

pub fn init(cfg: &Config) {
    let _ = PALETTE.set(ui_palette(cfg));
    let _ = MONO.set(cfg.font_family.clone());
}

pub fn p() -> &'static UiPalette {
    PALETTE.get_or_init(|| ui_palette(&Config::default()))
}

fn ui_palette(cfg: &Config) -> UiPalette {
    let mut palette = cfg.ui();
    // One glass tint for all chrome: depth comes from translucent overlays.
    palette.base = ui::GLASS;
    palette.mantle = ui::GLASS;
    palette.crust = ui::GLASS;
    palette.text = ui::TEXT;
    palette.subtext0 = ui::TEXT2;
    palette.overlay0 = ui::MUTED;
    palette
}

pub fn mono() -> String {
    MONO.get().cloned().unwrap_or_else(|| "Menlo".into())
}

pub fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

/// Large background surfaces honor `background-opacity`.
pub fn surface(hex: u32) -> Hsla {
    c(hex).opacity(p().opacity)
}

/// Neutral glass for interaction states and dividers, never solid gray fills.
pub fn glass(opacity: f32) -> Hsla {
    c(0xffffff).opacity(opacity)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chrome_uses_design_glass_without_changing_theme_accents() {
        let cfg = Config::default();
        let source = cfg.ui();
        let palette = ui_palette(&cfg);
        assert_eq!(
            (palette.base, palette.mantle, palette.crust),
            (ui::GLASS, ui::GLASS, ui::GLASS)
        );
        assert_eq!(palette.accents, source.accents);
        assert_eq!(palette.text, ui::TEXT);
    }

    #[test]
    fn glass_is_translucent_white() {
        let overlay = glass(0.06);
        assert_eq!(overlay, c(0xffffff).opacity(0.06));
    }
}

/// Design tokens of the Telar shell (glass chrome, text tiers, status accents).
pub mod ui {
    use gpui::{BoxShadow, Hsla, point, px};

    /// Window glass tint: rgba(22,24,32, opacity).
    pub const GLASS: u32 = 0x161820;
    /// Side panels add rgba(10,11,16,0.25) over the glass.
    pub const PANEL: u32 = 0x0a0b10;
    /// Menus and the command palette.
    pub const POPOVER: u32 = 0x1c1e28;
    pub const TEXT: u32 = 0xeceef2;
    pub const TEXT2: u32 = 0xc6cad2;
    pub const MUTED: u32 = 0x9aa1ad;
    pub const FAINT: u32 = 0x6b7280;
    pub const BLUE: u32 = 0x9cc0ff;
    pub const GREEN: u32 = 0xa6e3a1;
    pub const ORANGE: u32 = 0xf9b27a;
    pub const PURPLE: u32 = 0xd9c2ff;
    pub const RED: u32 = 0xf38ba8;
    /// Branch glyphs in menus.
    pub const VIOLET: u32 = 0xa78bfa;
    /// Completion menu surface: rgba(34,36,48,0.9) in the design.
    pub const MENU: u32 = 0x222430;

    /// Workspace colors offered by the color picker.
    pub const WS_COLORS: [(u32, &str); 8] = [
        (0x6d72f0, "Indigo"),
        (0x2bb5a8, "Teal"),
        (0xe0784a, "Orange"),
        (0xd65aa5, "Pink"),
        (0xe2b93b, "Amber"),
        (0x5aa9e6, "Blue"),
        (0x9a6cf0, "Violet"),
        (0x8b919c, "Gray"),
    ];

    /// Divider between regions.
    pub fn divider() -> Hsla {
        super::glass(0.07)
    }

    /// Soft colored glow used on status dots.
    pub fn glow(color: Hsla, radius: f32) -> Vec<BoxShadow> {
        vec![BoxShadow {
            color,
            offset: point(px(0.), px(0.)),
            blur_radius: px(radius),
            spread_radius: px(0.),
        }]
    }
}

/// Lucide icon paths (served by `crate::assets::Assets`).
pub mod svg {
    pub const PLUS: &str = "icons/plus.svg";
    pub const CHEVRON_DOWN: &str = "icons/chevron-down.svg";
    pub const LAYOUT_GRID: &str = "icons/layout-grid.svg";
    pub const CHEVRONS_UP_DOWN: &str = "icons/chevrons-up-down.svg";
    pub const COLUMNS_2: &str = "icons/columns-2.svg";
    pub const BOT: &str = "icons/bot.svg";
    pub const SEARCH: &str = "icons/search.svg";
    pub const PALETTE: &str = "icons/palette.svg";
    pub const TERMINAL: &str = "icons/terminal.svg";
    pub const FOLDER: &str = "icons/folder.svg";
    pub const X: &str = "icons/x.svg";
    pub const GIT_BRANCH: &str = "icons/git-branch.svg";
    pub const SQUARE_TERMINAL: &str = "icons/square-terminal.svg";
    pub const GIT_FORK: &str = "icons/git-fork.svg";
    pub const GIT_BRANCH_PLUS: &str = "icons/git-branch-plus.svg";
    pub const TRASH: &str = "icons/trash.svg";
}
