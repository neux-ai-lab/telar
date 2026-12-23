//! UI palette (Ghostty ANSI colors under the Telar design tokens) and icon paths.

use std::cell::RefCell;

use gpui::{Hsla, rgb};
use telarterm_config::{Config, Rgb, UiPalette};

// Telar owns a single UI window. Keep the resolved token snapshot on its UI
// thread for render helpers and GPUI paint callbacks that do not hold Telar.
thread_local! {
    static APPEARANCE: RefCell<Option<Appearance>> = const { RefCell::new(None) };
}

struct Appearance {
    palette: UiPalette,
    mono: String,
    tokens: [u32; 11],
    composer: ComposerColors,
    overlay: u32,
    tones: Tones,
}

/// The shell's three depths: `ground` is the window, the others are the pieces
/// on it (terminals; side panels and composer), told apart by tone alone.
#[derive(Clone, Copy)]
struct Tones {
    ground: Rgb,
    pane: Rgb,
    raised: Rgb,
    /// Dialogs, menus and notices, over any of the others. Always opaque.
    floating: Rgb,
    /// Alpha pieces are painted with: the smallest that can turn an opaque
    /// ground into either tone.
    lift: f32,
}

impl Tones {
    fn new(ground: Rgb, pane: Rgb, raised: Rgb, floating: Rgb) -> Self {
        let lift = [pane, raised]
            .into_iter()
            .flat_map(|tone| channels(ground, tone))
            .map(|(from, to)| {
                if to > from {
                    (to - from) / (255. - from)
                } else if to < from {
                    (from - to) / from
                } else {
                    0.
                }
            })
            .fold(0., f32::max);
        Self {
            ground,
            pane,
            raised,
            floating,
            lift,
        }
    }

    /// Pieces lie over the ground, so both add up. The ground gives way for
    /// the sum to be exactly the window opacity the user chose.
    fn ground_alpha(&self, opacity: f32) -> f32 {
        if self.lift >= 1. {
            return if opacity >= 1. { 1. } else { 0. };
        }
        ((opacity - self.lift) / (1. - self.lift)).clamp(0., 1.)
    }

    /// Overlay that, over the ground, shows `tone` at the window opacity.
    fn over_ground(&self, tone: Rgb, opacity: f32) -> Hsla {
        if self.lift == 0. {
            return c(tone.hex()).opacity(0.);
        }
        if opacity <= self.lift {
            return c(tone.hex()).opacity(opacity);
        }
        let [r, g, b] = channels(self.ground, tone).map(|(from, to)| {
            (from + (to - from) * opacity / self.lift)
                .round()
                .clamp(0., 255.) as u8
        });
        c(Rgb(r, g, b).hex()).opacity(self.lift)
    }

    fn telar() -> Self {
        Self::new(
            rgb_components(ui::PANEL_DEFAULT),
            rgb_components(ui::GLASS_DEFAULT),
            rgb_components(0x1f222b),
            rgb_components(0x282c37),
        )
    }

    /// Derived from a terminal theme. The terminals keep the theme's own
    /// background, except near black, where nothing darker is left for the ground.
    fn of(cfg: &Config) -> Self {
        let (bg, fg) = (cfg.background, cfg.foreground);
        let black = Rgb(0, 0, 0);
        if !cfg.is_dark() {
            Self::new(bg.mix(black, 0.10), bg, bg.mix(black, 0.04), bg)
        } else if bg.0.max(bg.1).max(bg.2) < 0x10 {
            Self::new(bg, bg.mix(fg, 0.05), bg.mix(fg, 0.10), bg.mix(fg, 0.14))
        } else {
            Self::new(bg.mix(black, 0.5), bg, bg.mix(fg, 0.05), bg.mix(fg, 0.10))
        }
    }

    fn current() -> Self {
        APPEARANCE.with(|state| {
            state
                .borrow()
                .as_ref()
                .map_or_else(Self::telar, |a| a.tones)
        })
    }
}

pub fn set(cfg: &Config, is_default: bool, accent: Option<u32>) {
    let mut p = cfg.ui();
    let fg = cfg.foreground.hex();
    let source_blue = p.blue;
    if is_default {
        p.base = ui::GLASS_DEFAULT;
        p.mantle = ui::GLASS_DEFAULT;
        p.crust = ui::GLASS_DEFAULT;
        p.text = ui::TEXT_DEFAULT;
        p.subtext0 = ui::TEXT2_DEFAULT;
        p.overlay0 = ui::MUTED_DEFAULT;
    } else {
        p.overlay0 = readable(
            cfg.background.mix(cfg.foreground, 0.68).hex(),
            cfg.background,
            fg,
        );
        p.subtext0 = readable(p.subtext0, cfg.background, fg);
        p.blue = readable(accent.unwrap_or(p.blue), cfg.background, fg);
    }
    let tokens = if is_default {
        [
            ui::GLASS_DEFAULT,
            ui::TEXT_DEFAULT,
            ui::TEXT2_DEFAULT,
            ui::MUTED_DEFAULT,
            ui::FAINT_DEFAULT,
            ui::BLUE_DEFAULT,
            ui::GREEN_DEFAULT,
            ui::ORANGE_DEFAULT,
            ui::PURPLE_DEFAULT,
            ui::RED_DEFAULT,
            ui::VIOLET_DEFAULT,
        ]
    } else {
        [
            p.base,
            p.text,
            p.subtext0,
            p.overlay0,
            readable(
                cfg.background.mix(cfg.foreground, 0.58).hex(),
                cfg.background,
                fg,
            ),
            readable(accent.unwrap_or(p.blue), cfg.background, fg),
            readable(p.green, cfg.background, fg),
            readable(p.peach, cfg.background, fg),
            readable(p.mauve, cfg.background, fg),
            readable(p.red, cfg.background, fg),
            readable(p.lavender, cfg.background, fg),
        ]
    };
    let composer = ComposerColors::new(
        cfg.background,
        p.text,
        [
            p.green,
            p.red,
            accent.unwrap_or(source_blue),
            p.peach,
            p.mauve,
            p.teal,
            p.yellow,
        ],
    );
    APPEARANCE.with(|state| {
        *state.borrow_mut() = Some(Appearance {
            palette: p,
            mono: cfg.font_family.clone(),
            tokens,
            composer,
            overlay: if is_default || cfg.is_dark() {
                0xffffff
            } else {
                0
            },
            tones: if is_default {
                Tones::telar()
            } else {
                Tones::of(cfg)
            },
        })
    });
}

pub fn set_opacity(opacity: f32) {
    APPEARANCE.with(|state| {
        if let Some(appearance) = state.borrow_mut().as_mut() {
            appearance.palette.opacity = opacity;
        }
    });
}

fn opacity() -> f32 {
    APPEARANCE.with(|state| {
        state
            .borrow()
            .as_ref()
            .map_or(1., |appearance| appearance.palette.opacity)
    })
}

fn channels(from: Rgb, to: Rgb) -> [(f32, f32); 3] {
    [(from.0, to.0), (from.1, to.1), (from.2, to.2)]
        .map(|(from, to)| (f32::from(from), f32::from(to)))
}

fn rgb_components(color: u32) -> Rgb {
    Rgb((color >> 16) as u8, (color >> 8) as u8, color as u8)
}

fn contrast(a: Rgb, b: Rgb) -> f32 {
    let linear = |n: u8| {
        let s = f32::from(n) / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    let luminance = |c: Rgb| 0.2126 * linear(c.0) + 0.7152 * linear(c.1) + 0.0722 * linear(c.2);
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn readable(color: u32, background: Rgb, fallback: u32) -> u32 {
    if contrast(rgb_components(color), background) >= 4.5 {
        color
    } else {
        fallback
    }
}

/// Preserve a theme's hue when a syntax color needs more contrast. Compute
/// once per theme, not while typing or painting the input.
fn syntax_ink(seed: u32, bg: Rgb, minimum: f32) -> u32 {
    let seed = rgb_components(seed);
    if contrast(seed, bg) >= minimum {
        return seed.hex();
    }
    let dark = Rgb(0, 0, 0);
    let light = Rgb(255, 255, 255);
    let ink = if contrast(dark, bg) > contrast(light, bg) {
        dark
    } else {
        light
    };
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..8 {
        let t = (low + high) * 0.5;
        if contrast(seed.mix(ink, t), bg) >= minimum {
            high = t;
        } else {
            low = t;
        }
    }
    seed.mix(ink, high).hex()
}

#[derive(Clone, Copy)]
struct ComposerColors {
    accents: [u32; 7],
    muted: u32,
}

impl ComposerColors {
    const DEFAULT: Self = Self {
        accents: [
            0xa6e3a1, 0xf38ba8, 0x9cc0ff, 0xf9b27a, 0xd9c2ff, 0x94e2d5, 0xf9e2af,
        ],
        muted: 0x9aa1ad,
    };

    fn new(bg: Rgb, foreground: u32, accents: [u32; 7]) -> Self {
        Self {
            accents: accents.map(|accent| syntax_ink(accent, bg, 4.5)),
            muted: syntax_ink(bg.mix(rgb_components(foreground), 0.60).hex(), bg, 3.2),
        }
    }

    fn current() -> Self {
        APPEARANCE.with(|state| {
            state
                .borrow()
                .as_ref()
                .map_or(Self::DEFAULT, |a| a.composer)
        })
    }
}

pub fn composer_color(kind: telarterm_complete::HlKind, valid: bool) -> Hsla {
    use telarterm_complete::HlKind;
    let colors = ComposerColors::current();
    c(match kind {
        HlKind::Command if valid => colors.accents[0],
        HlKind::Command => colors.accents[1],
        HlKind::Flag => colors.accents[2],
        HlKind::String => colors.accents[3],
        HlKind::Variable => colors.accents[4],
        HlKind::Path => colors.accents[5],
        HlKind::Operator => colors.accents[6],
        HlKind::Comment => colors.muted,
    })
}

pub fn composer_ghost() -> Hsla {
    c(ComposerColors::current().muted)
}

pub fn p() -> UiPalette {
    APPEARANCE
        .with(|state| state.borrow().as_ref().map(|s| s.palette.clone()))
        .unwrap_or_else(|| {
            let mut p = Config::default().ui();
            p.text = ui::TEXT_DEFAULT;
            p.overlay0 = ui::MUTED_DEFAULT;
            p
        })
}

pub fn mono() -> String {
    APPEARANCE
        .with(|state| state.borrow().as_ref().map(|s| s.mono.clone()))
        .unwrap_or_else(|| "Menlo".into())
}

pub fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

/// Corner radius of the pieces that make up the window.
pub const PIECE_RADIUS: f32 = 14.;
/// Space between pieces, and between them and the window edge.
pub const GAP: f32 = 8.;

/// The window behind every piece. Painted once, at the root.
pub fn ground() -> Hsla {
    let tones = Tones::current();
    c(tones.ground.hex()).opacity(tones.ground_alpha(opacity()))
}

/// Terminals and other content, over the ground.
pub fn pane() -> Hsla {
    let tones = Tones::current();
    tones.over_ground(tones.pane, opacity())
}

/// Side panels and the composer, over the ground.
pub fn raised() -> Hsla {
    let tones = Tones::current();
    tones.over_ground(tones.raised, opacity())
}

/// Opaque `raised`, for controls that must cover the text under them.
pub fn raised_solid() -> Hsla {
    c(Tones::current().raised.hex())
}

/// Recessed track of segmented controls and meters, over a raised piece.
pub fn well() -> Hsla {
    c(Tones::current().ground.hex()).opacity(0.8)
}

/// Selected row or tab: a flat fill, no border.
pub fn selected() -> Hsla {
    glass(0.10)
}

/// Floating palettes, popovers and dialogs are opaque and the lightest tone of all.
pub fn overlay_surface() -> Hsla {
    c(Tones::current().floating.hex())
}

/// Edge of floating surfaces, for when they cover a piece of a similar tone.
pub fn hairline() -> Hsla {
    glass(0.10)
}

pub fn modal_scrim() -> Hsla {
    c(0).opacity(0.28 * p().opacity)
}

/// Neutral glass for interaction states and dividers, never solid gray fills.
pub fn glass(opacity: f32) -> Hsla {
    c(APPEARANCE.with(|s| s.borrow().as_ref().map_or(0xffffff, |a| a.overlay))).opacity(opacity)
}

/// Design tokens of the Telar shell (glass chrome, text tiers, status accents).
pub mod ui {
    use gpui::Hsla;

    /// Window glass tint: rgba(22,24,32, opacity).
    pub(super) const GLASS_DEFAULT: u32 = 0x161820;
    pub fn glass() -> u32 {
        super::APPEARANCE.with(|s| s.borrow().as_ref().map_or(GLASS_DEFAULT, |a| a.tokens[0]))
    }
    /// The window behind the pieces.
    pub(super) const PANEL_DEFAULT: u32 = 0x0a0b10;
    pub(super) const TEXT_DEFAULT: u32 = 0xeceef2;
    pub fn text() -> u32 {
        super::APPEARANCE.with(|s| s.borrow().as_ref().map_or(TEXT_DEFAULT, |a| a.tokens[1]))
    }
    pub(super) const TEXT2_DEFAULT: u32 = 0xc6cad2;
    pub fn text2() -> u32 {
        super::APPEARANCE.with(|s| s.borrow().as_ref().map_or(TEXT2_DEFAULT, |a| a.tokens[2]))
    }
    pub(super) const MUTED_DEFAULT: u32 = 0x9aa1ad;
    pub fn muted() -> u32 {
        super::APPEARANCE.with(|s| s.borrow().as_ref().map_or(MUTED_DEFAULT, |a| a.tokens[3]))
    }
    pub(super) const FAINT_DEFAULT: u32 = 0x6b7280;
    pub fn faint() -> u32 {
        super::APPEARANCE.with(|s| s.borrow().as_ref().map_or(FAINT_DEFAULT, |a| a.tokens[4]))
    }
    pub(super) const BLUE_DEFAULT: u32 = 0x9cc0ff;
    pub fn blue() -> u32 {
        super::APPEARANCE.with(|s| s.borrow().as_ref().map_or(BLUE_DEFAULT, |a| a.tokens[5]))
    }
    pub(super) const GREEN_DEFAULT: u32 = 0xa6e3a1;
    pub fn green() -> u32 {
        super::APPEARANCE.with(|s| s.borrow().as_ref().map_or(GREEN_DEFAULT, |a| a.tokens[6]))
    }
    pub(super) const ORANGE_DEFAULT: u32 = 0xf9b27a;
    pub fn orange() -> u32 {
        super::APPEARANCE.with(|s| s.borrow().as_ref().map_or(ORANGE_DEFAULT, |a| a.tokens[7]))
    }
    pub(super) const PURPLE_DEFAULT: u32 = 0xd9c2ff;
    pub fn purple() -> u32 {
        super::APPEARANCE.with(|s| s.borrow().as_ref().map_or(PURPLE_DEFAULT, |a| a.tokens[8]))
    }
    pub(super) const RED_DEFAULT: u32 = 0xf38ba8;
    pub fn red() -> u32 {
        super::APPEARANCE.with(|s| s.borrow().as_ref().map_or(RED_DEFAULT, |a| a.tokens[9]))
    }
    /// Branch glyphs in menus.
    pub(super) const VIOLET_DEFAULT: u32 = 0xa78bfa;
    pub fn violet() -> u32 {
        super::APPEARANCE.with(|s| s.borrow().as_ref().map_or(VIOLET_DEFAULT, |a| a.tokens[10]))
    }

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
}

/// Lucide icon paths (served by `crate::assets::Assets`).
pub mod svg {
    pub const DATABASE: &str = "icons/database.svg";
    pub const BRACES: &str = "icons/braces.svg";
    pub const FILE_CODE: &str = "icons/file-code.svg";
    pub const FILE_TEXT: &str = "icons/file-text.svg";
    pub const FOLDER_OPEN: &str = "icons/folder-open.svg";
    pub const LOCK: &str = "icons/lock.svg";
    pub const MAXIMIZE_2: &str = "icons/maximize-2.svg";
    pub const MINIMIZE_2: &str = "icons/minimize-2.svg";
    pub const LANG_CSS: &str = "icons/lang-css.svg";
    pub const LANG_DOCKER: &str = "icons/lang-docker.svg";
    pub const LANG_GO: &str = "icons/lang-go.svg";
    pub const LANG_HTML: &str = "icons/lang-html.svg";
    pub const LANG_JAVASCRIPT: &str = "icons/lang-javascript.svg";
    pub const LANG_MARKDOWN: &str = "icons/lang-markdown.svg";
    pub const LANG_PYTHON: &str = "icons/lang-python.svg";
    pub const LANG_REACT: &str = "icons/lang-react.svg";
    pub const LANG_RUST: &str = "icons/lang-rust.svg";
    pub const LANG_TYPESCRIPT: &str = "icons/lang-typescript.svg";
    pub const PLUS: &str = "icons/plus.svg";
    pub const CHEVRON_DOWN: &str = "icons/chevron-down.svg";
    pub const INBOX: &str = "icons/inbox.svg";
    pub const CHEVRON_RIGHT: &str = "icons/chevron-right.svg";
    pub const LAYOUT_GRID: &str = "icons/layout-grid.svg";
    pub const LAYOUT_DASHBOARD: &str = "icons/layout-dashboard.svg";
    pub const CHEVRONS_UP_DOWN: &str = "icons/chevrons-up-down.svg";
    pub const COLUMNS_2: &str = "icons/columns-2.svg";
    pub const BOT: &str = "icons/bot.svg";
    pub const SEARCH: &str = "icons/search.svg";
    pub const SETTINGS: &str = "icons/settings.svg";
    pub const PALETTE: &str = "icons/palette.svg";
    pub const TERMINAL: &str = "icons/terminal.svg";
    pub const FOLDER: &str = "icons/folder.svg";
    pub const X: &str = "icons/x.svg";
    pub const TRASH: &str = "icons/trash.svg";
    pub const GIT_BRANCH: &str = "icons/git-branch.svg";
    pub const SQUARE_TERMINAL: &str = "icons/square-terminal.svg";
    pub const GIT_FORK: &str = "icons/git-fork.svg";
    pub const GIT_BRANCH_PLUS: &str = "icons/git-branch-plus.svg";
    pub const FILE: &str = "icons/file.svg";
    pub const IMAGE: &str = "icons/image.svg";
    pub const CIRCLE: &str = "icons/circle.svg";
    pub const GLOBE: &str = "icons/globe.svg";
    pub const SERVER: &str = "icons/server.svg";
    pub const CODE: &str = "icons/code.svg";
    pub const COPY: &str = "icons/copy.svg";
    pub const ROTATE_CW: &str = "icons/rotate-cw.svg";
    pub const SQUARE: &str = "icons/square.svg";
    pub const COFFEE: &str = "icons/coffee.svg";
    pub const HOUSE: &str = "icons/house.svg";
    pub const ARROW_UP: &str = "icons/arrow-up.svg";
    pub const CHECK: &str = "icons/check.svg";
    pub const MESSAGE_SQUARE: &str = "icons/message-square.svg";
    // Agent logos (Claude, Codex, OpenCode), filled shapes tinted at render time.
    pub const CLAUDE: &str = "icons/claude.svg";
    pub const CODEX: &str = "icons/codex.svg";
    pub const OPENCODE: &str = "icons/opencode.svg";
}

#[cfg(test)]
mod opacity_tests {
    use super::*;

    #[test]
    fn light_composer_accents_keep_distinct_hues_and_contrast() {
        let bg = Rgb(250, 244, 237);
        let green = syntax_ink(0x96cf89, bg, 4.5);
        let blue = syntax_ink(0x88b6e4, bg, 4.5);
        let red = syntax_ink(0xee919e, bg, 4.5);
        for color in [green, blue, red] {
            assert!(contrast(rgb_components(color), bg) >= 4.5);
        }
        assert_ne!(green, blue);
        assert_ne!(green, red);
        assert_ne!(red, blue);
    }

    #[test]
    fn pieces_show_their_tone_at_the_window_opacity() {
        let premultiplied = |color: Hsla| {
            let color = gpui::Rgba::from(color);
            ([color.r, color.g, color.b].map(|v| v * color.a), color.a)
        };
        let (dark, light) = (Rgb(10, 11, 16), Rgb(225, 220, 213));
        for (ground, tone, other) in [
            (dark, Rgb(22, 24, 32), Rgb(31, 34, 43)),
            (dark, Rgb(31, 34, 43), Rgb(22, 24, 32)),
            (light, Rgb(250, 244, 237), Rgb(240, 234, 228)),
            (light, Rgb(255, 255, 255), Rgb(245, 245, 245)),
            (Rgb(0, 0, 0), Rgb(0, 0, 0), Rgb(0, 0, 0)),
        ] {
            let tones = Tones::new(ground, tone, other, other);
            for opacity in [1.0, 0.82, 0.4, 0.05] {
                let base = c(ground.hex()).opacity(tones.ground_alpha(opacity));
                let (under, under_a) = premultiplied(base);
                let (over, over_a) = premultiplied(tones.over_ground(tone, opacity));
                assert!((over_a + under_a * (1. - over_a) - opacity).abs() < 0.001);
                for (i, want) in [tone.0, tone.1, tone.2].into_iter().enumerate() {
                    let got = over[i] + under[i] * (1. - over_a);
                    let want = f32::from(want) / 255. * opacity;
                    assert!((got - want).abs() < 0.006, "{tone:?} at {opacity}");
                }
            }
        }
    }

    #[test]
    fn every_chrome_background_tracks_window_opacity() {
        set(&Config::default(), true, None);
        for alpha in [1.0, 0.82, 0.4, 0.01] {
            set_opacity(alpha);
            for piece in [pane(), raised()] {
                let total = ground().a + piece.a * (1. - ground().a);
                assert!(
                    (total - alpha).abs() < 0.001,
                    "every piece must have exactly the opacity set by the user"
                );
            }
            assert_eq!(overlay_surface().a, 1.0);
            assert_eq!(modal_scrim().a, 0.28 * alpha);
            assert_eq!(c(ui::text()).a, 1.0);
        }
    }
}
