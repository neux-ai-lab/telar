//! UI palette derived at startup from the user's Ghostty theme, plus Nerd Font icons.

use std::sync::OnceLock;

use gpui::{Hsla, rgb};
use telarterm_config::{Config, UiPalette};

static PALETTE: OnceLock<UiPalette> = OnceLock::new();
static FONTS: OnceLock<(String, String)> = OnceLock::new();

pub fn init(cfg: &Config) {
    let _ = PALETTE.set(cfg.ui());
    let f = cfg.font_family.clone();
    let lower = f.to_lowercase();
    let nerd = lower.contains("nerd") || lower.ends_with(" nf") || lower.ends_with(" nfm") || lower.ends_with(" nfp");
    let icon = if nerd { f.clone() } else { "Symbols Nerd Font Mono".to_string() };
    let _ = FONTS.set((f, icon));
}

pub fn p() -> &'static UiPalette {
    PALETTE.get_or_init(|| Config::default().ui())
}

pub fn mono() -> String {
    FONTS.get().map(|f| f.0.clone()).unwrap_or_else(|| "Menlo".into())
}

pub fn icon_font() -> String {
    FONTS.get().map(|f| f.1.clone()).unwrap_or_else(|| "Symbols Nerd Font Mono".into())
}

pub fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

/// Large background surfaces honor `background-opacity`.
pub fn surface(hex: u32) -> Hsla {
    c(hex).opacity(p().opacity)
}

pub mod icon {
    pub const TERMINAL: &str = "\u{f489}";
    pub const BRANCH: &str = "\u{e725}";
    pub const FOLDER: &str = "\u{f07b}";
    pub const REPO: &str = "\u{f401}";
    pub const PLUS: &str = "\u{f067}";
    pub const CLOSE: &str = "\u{f00d}";
    pub const PLUG: &str = "\u{f1e6}";
    pub const GLOBE: &str = "\u{f0ac}";
    pub const ROBOT: &str = "\u{f06a9}";
    pub const SUBAGENT: &str = "\u{f0645}";
    pub const SPLIT: &str = "\u{f0db}";
    pub const CHECK: &str = "\u{f00c}";
    pub const HOOK: &str = "\u{f0c1}";
}
