//! Local appearance preferences and palette loading. YAML is data, not configuration commands.
use anyhow::{Context as _, Result, anyhow, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
};
use telarterm_config::{Config, Rgb};
use telarterm_workspace::Store;

pub const DEFAULT: &str = "telar:default";
pub const GHOSTTY: &str = "telar:ghostty";
/// What the default theme (`GHOSTTY`: Ghostty's colors when configured,
/// Telar's own otherwise) is called in pickers.
pub const DEFAULT_THEME_NAME: &str = "Telar (Default)";
/// Best-known themes, one variant per family, for short lists like the
/// welcome tour. Settings lists every theme.
pub const POPULAR_THEMES: [&str; 11] = [
    "classic:tokyo-night",
    "classic:rose-pine",
    "warp:dracula",
    "warp:gruvbox_dark",
    "warp:solarized_dark",
    "warp:warp_dark",
    "warp:solarized_light",
    "warp:cyber_wave",
    "warp:dark_city",
    "warp:willow_dream",
    "warp:snowy",
];
pub const CLASSIC_COUNT: usize = 7;
const KEY: &str = "appearance.v1";
const MAX_YAML: usize = 256 * 1024;
const ANSI: [&str; 8] = [
    "black", "red", "green", "yellow", "blue", "magenta", "cyan", "white",
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Palette {
    pub background: u32,
    pub foreground: u32,
    pub ansi: [Option<u32>; 16],
    pub accent: Option<u32>,
    pub cursor: Option<u32>,
    pub cursor_text: Option<u32>,
    pub selection: Option<u32>,
    pub selection_text: Option<u32>,
}

impl Palette {
    pub fn from_config(c: &Config) -> Self {
        Self {
            background: c.background.hex(),
            foreground: c.foreground.hex(),
            ansi: c.palette.map(|x| x.map(Rgb::hex)),
            accent: None,
            cursor: c.cursor_color.map(Rgb::hex),
            cursor_text: c.cursor_text.map(Rgb::hex),
            selection: c.selection_background.map(Rgb::hex),
            selection_text: c.selection_foreground.map(Rgb::hex),
        }
    }

    fn apply(&self, c: &mut Config) {
        let rgb = |n: u32| Rgb((n >> 16) as u8, (n >> 8) as u8, n as u8);
        c.background = rgb(self.background);
        c.foreground = rgb(self.foreground);
        c.palette = self.ansi.map(|n| n.map(rgb));
        c.cursor_color = self.cursor.map(rgb);
        c.cursor_text = self.cursor_text.map(rgb);
        c.selection_background = self.selection.map(rgb);
        c.selection_foreground = self.selection_text.map(rgb);
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Theme {
    pub id: String,
    pub name: String,
    pub palette: Palette,
}

/// Window material is a global preference, independent of the selected palette.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowBlur {
    FollowTheme,
    On,
    #[default]
    Off,
}

/// Which agent events raise a notification.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotifyPrefs {
    pub done: bool,
    pub waiting: bool,
    pub error: bool,
    /// Quiet mode: no agent notifications at all, whatever the kinds above say.
    pub quiet: bool,
}

impl Default for NotifyPrefs {
    fn default() -> Self {
        Self {
            done: true,
            waiting: true,
            error: true,
            quiet: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub active: String,
    pub blur: WindowBlur,
    pub blur_radius: u8,
    pub window_opacity: u8,
    pub imported: Vec<Theme>,
    pub agents: BTreeMap<String, u32>,
    pub notifications: NotifyPrefs,
    pub block_style: telarterm_term::blocks::Style,
    /// Color commands in block headers (program, flags, strings…).
    pub highlight_commands: bool,
    /// List each working copy's changed files under its terminals.
    pub show_changes: bool,
    /// Terminals and agents only: no file viewer, file tree or changed files.
    pub focus_mode: bool,
    /// The welcome tour was finished or skipped.
    pub onboarded: bool,
    /// Keys of the new features the tour already offered (see `Step::feature`).
    pub seen_features: BTreeSet<String>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            active: GHOSTTY.into(),
            blur: WindowBlur::Off,
            blur_radius: 20,
            window_opacity: 82,
            imported: vec![],
            agents: BTreeMap::new(),
            notifications: NotifyPrefs::default(),
            block_style: telarterm_term::blocks::Style::Disabled,
            highlight_commands: false,
            show_changes: true,
            focus_mode: false,
            onboarded: false,
            seen_features: BTreeSet::new(),
        }
    }
}

impl Preferences {
    pub fn load(store: &Store) -> (Self, Option<String>) {
        match store.get(KEY) {
            None => (Self::default(), None),
            Some(value) => match Self::decode(&value) {
                Ok(prefs) => (prefs, None),
                Err(_) => (
                    Self::default(),
                    Some("Saved appearance preferences could not be read.".into()),
                ),
            },
        }
    }

    fn decode(value: &str) -> serde_json::Result<Self> {
        let json: serde_json::Value = serde_json::from_str(value)?;
        let legacy_blur_missing = json.get("blur").is_none();
        let legacy = json
            .get("window_opacity")
            .is_none()
            .then(|| json.get("blur_amount").and_then(serde_json::Value::as_u64))
            .flatten();
        let mut prefs: Self = serde_json::from_value(json)?;
        if legacy_blur_missing {
            prefs.blur = WindowBlur::FollowTheme;
        }
        if prefs.active == DEFAULT {
            prefs.active = GHOSTTY.into();
        }
        if let Some(tenths) = legacy {
            // Preserve the tint of the former blur-as-opacity slider.
            prefs.window_opacity = 100 - 6 * tenths.clamp(1, 10) as u8;
        }
        prefs.window_opacity = prefs.window_opacity.clamp(1, 100);
        prefs.blur_radius = prefs.blur_radius.clamp(1, 64);
        Ok(prefs)
    }

    pub fn save(&self, store: &Store) -> Result<()> {
        store.set(KEY, &serde_json::to_string(self)?)
    }

    pub fn select(&mut self, mut theme: Theme) {
        if let Some(old) = self
            .imported
            .iter()
            .find(|t| t.name == theme.name && t.palette == theme.palette)
        {
            self.active = old.id.clone();
        } else {
            let next = self
                .imported
                .iter()
                .filter_map(|t| t.id.strip_prefix("import:")?.parse::<u64>().ok())
                .max()
                .unwrap_or(0);
            theme.id = format!("import:{}", next.saturating_add(1));
            self.active = theme.id.clone();
            self.imported.push(theme);
        }
    }

    pub fn custom_opacity(&self) -> f32 {
        f32::from(self.window_opacity.clamp(1, 100)) / 100.0
    }

    pub fn resolve(&self, baseline: &Config, builtins: &[Theme]) -> Effective {
        let mut config = baseline.clone();
        // Telar Default is solid; transparency is opt-in through Window blur.
        config.background = Rgb(0x16, 0x18, 0x20);
        config.background_opacity = 1.0;
        let mut result = Effective {
            config,
            accent: None,
            is_default: true,
            error: None,
        };
        if self.active == GHOSTTY || self.active == DEFAULT {
            let ghostty = Config::load();
            if ghostty.sources.is_empty() {
                result.error = Some("No Ghostty configuration found. Using Telar Default.".into());
            } else {
                Palette::from_config(&ghostty).apply(&mut result.config);
                // The primary theme keeps its Ghostty colors but never inherits
                // Ghostty's transparent background or native blur.
                result.config.background_opacity = 1.0;
                result.is_default = false;
            }
        } else if let Some(theme) = builtins
            .iter()
            .chain(&self.imported)
            .find(|t| t.id == self.active)
        {
            theme.palette.apply(&mut result.config);
            result.config.background_opacity = 1.0;
            result.accent = theme.palette.accent;
            result.is_default = false;
        } else if self.active != DEFAULT {
            result.error = Some("The saved theme is unavailable. Using Telar Default.".into());
        }
        result.config.background_opacity = match self.blur {
            WindowBlur::FollowTheme => result.config.background_opacity,
            WindowBlur::On => self.custom_opacity(),
            WindowBlur::Off => 1.0,
        };
        result
    }
}

pub struct Effective {
    pub config: Config,
    pub accent: Option<u32>,
    pub is_default: bool,
    pub error: Option<String>,
}

pub fn color(text: &str) -> Option<u32> {
    let hex = text.trim().strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(hex, 16).ok()
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Tone {
    Solid(String),
    Vertical { top: String, bottom: String },
    Horizontal { left: String, right: String },
}

impl Tone {
    fn rgb(&self) -> Result<u32> {
        fn parse(s: &str) -> Result<u32> {
            color(s).ok_or_else(|| anyhow!("Expected a #RRGGBB color"))
        }
        match self {
            Self::Solid(s) => parse(s),
            Self::Vertical { top, bottom }
            | Self::Horizontal {
                left: top,
                right: bottom,
            } => {
                let (a, b) = (parse(top)?, parse(bottom)?);
                Ok([16, 8, 0].into_iter().fold(0, |rgb, shift| {
                    rgb | (((((a >> shift) & 255) + ((b >> shift) & 255)) / 2) << shift)
                }))
            }
        }
    }
}

#[derive(Default, Deserialize)]
struct Ansi {
    #[serde(default)]
    normal: BTreeMap<String, String>,
    #[serde(default)]
    bright: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct Warp {
    name: Option<String>,
    background: Tone,
    foreground: String,
    accent: Option<Tone>,
    cursor: Option<String>,
    #[serde(default)]
    terminal_colors: Ansi,
}

fn parse_warp(src: &str, fallback: &str, id: String) -> Result<Theme> {
    ensure!(src.len() <= MAX_YAML, "Theme exceeds 256 KiB");
    let options = serde_saphyr::options! {
        budget: serde_saphyr::budget! {
            max_documents: 1,
            max_depth: 16,
            max_aliases: 0,
            max_anchors: 0,
            max_inclusion_depth: 0,
            max_nodes: 4096,
        },
    };
    let w: Warp =
        serde_saphyr::from_str_with_options(src, options).context("Invalid Warp theme YAML")?;
    let parse = |s: &str| color(s).ok_or_else(|| anyhow!("Expected a #RRGGBB color"));
    let accent = w.accent.map(|tone| tone.rgb()).transpose()?;
    let mut ansi = [None; 16];
    for (i, key) in ANSI.iter().enumerate() {
        ansi[i] = w
            .terminal_colors
            .normal
            .get(*key)
            .map(|s| parse(s))
            .transpose()?;
        ansi[i + 8] = w
            .terminal_colors
            .bright
            .get(*key)
            .map(|s| parse(s))
            .transpose()?;
    }
    let name = w
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback);
    Ok(Theme {
        id,
        name: name.chars().filter(|c| !c.is_control()).take(120).collect(),
        palette: Palette {
            background: w.background.rgb()?,
            foreground: parse(&w.foreground)?,
            ansi,
            accent,
            cursor: w.cursor.as_deref().map(parse).transpose()?.or(accent),
            cursor_text: None,
            selection: None,
            selection_text: None,
        },
    })
}

pub fn read_warp(path: &Path) -> Result<Theme> {
    ensure!(
        path.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| ["yaml", "yml"].iter().any(|x| e.eq_ignore_ascii_case(x))),
        "Choose a .yaml or .yml theme"
    );
    ensure!(fs::metadata(path)?.is_file(), "Choose a regular theme file");
    let mut src = String::new();
    fs::File::open(path)?
        .take((MAX_YAML + 1) as u64)
        .read_to_string(&mut src)?;
    parse_warp(
        &src,
        &label(
            path.file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Warp Theme"),
        ),
        String::new(),
    )
}

fn label(stem: &str) -> String {
    stem.split(['_', '-'])
        .map(|word| {
            let mut c = word.chars();
            c.next()
                .map(|x| x.to_uppercase().chain(c).collect::<String>())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn local_warp() -> Vec<Theme> {
    fn scan(root: &Path, depth: u8, out: &mut Vec<Theme>) {
        if depth > 8 {
            return;
        }
        let Ok(entries) = fs::read_dir(root) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            if name.to_string_lossy().starts_with('.') || name == "warp_bundled" {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                scan(&entry.path(), depth + 1, out);
            } else if kind.is_file()
                && let Ok(mut theme) = read_warp(&entry.path())
            {
                theme.id = format!("local:{}", entry.path().display());
                out.push(theme);
            }
        }
    }
    let Some(home) = dirs::home_dir() else {
        return vec![];
    };
    let mut out = vec![];
    scan(&home.join(".warp/themes"), 0, &mut out);
    out.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
    out
}

pub fn builtins() -> Vec<Theme> {
    let mut out = vec![];
    macro_rules! classic {
        ($id:literal, $name:literal, $file:literal) => {
            out.push(Theme {
                id: concat!("classic:", $id).into(),
                name: $name.into(),
                palette: Palette::from_config(&Config::from_color_theme(include_str!(concat!(
                    "../themes/classics/",
                    $file
                )))),
            });
        };
    }
    classic!("rose-pine", "Rosé Pine", "Rose Pine");
    classic!("rose-pine-moon", "Rosé Pine Moon", "Rose Pine Moon");
    classic!("rose-pine-dawn", "Rosé Pine Dawn", "Rose Pine Dawn");
    classic!("tokyo-night", "Tokyo Night", "TokyoNight Night");
    classic!("tokyo-storm", "Tokyo Night Storm", "TokyoNight Storm");
    classic!("tokyo-moon", "Tokyo Night Moon", "TokyoNight Moon");
    classic!("tokyo-day", "Tokyo Night Day", "TokyoNight Day");
    macro_rules! warp {
        ($($stem:literal),+) => {$(
            let name = label($stem);
            let data = include_str!(concat!("../themes/warp/", $stem, ".yaml"));
            out.push(parse_warp(data, &name, concat!("warp:", $stem).into()).expect("bundled Warp palette"));
        )+};
    }
    warp!(
        "cyber_wave",
        "dark_city",
        "dracula",
        "fancy_dracula",
        "gruvbox_dark",
        "gruvbox_light",
        "jellyfish",
        "koi",
        "leafy",
        "marble",
        "pink_city",
        "red_rock",
        "snowy",
        "solarized_dark",
        "solarized_light",
        "warp",
        "warp_dark",
        "warp_light",
        "willow_dream"
    );
    out
}

pub fn import_path(path: PathBuf) -> Result<Theme> {
    read_warp(&path).with_context(|| {
        format!(
            "Could not import {}",
            path.file_name().unwrap_or_default().to_string_lossy()
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_catalog_is_complete() {
        let catalog = builtins();
        assert_eq!(catalog.len(), 26);
        assert!(
            catalog
                .iter()
                .all(|t| t.palette.ansi.iter().all(Option::is_some))
        );
    }

    #[test]
    fn popular_themes_exist_once_per_family() {
        let catalog = builtins();
        let mut families = std::collections::HashSet::new();
        for id in POPULAR_THEMES {
            assert!(catalog.iter().any(|t| t.id == id), "{id} is not bundled");
            let family = id
                .split(':')
                .nth(1)
                .unwrap()
                .split(['-', '_'])
                .next()
                .unwrap();
            // Solarized light and dark are the one deliberate pair.
            if family != "solarized" {
                assert!(families.insert(family), "{id} repeats a family");
            }
        }
    }

    #[test]
    fn warp_normalizes_gradients_and_validates_colors() {
        let yaml = "background: {top: '#102030', bottom: '#304050'}\nforeground: '#ffffff'\naccent: '#ffff00'\nbackground_image: {path: /not/read}\nterminal_colors: {normal: {red: '#123456'}}\n";
        let theme = parse_warp(yaml, "Test", "test".into()).unwrap();
        assert_eq!(theme.palette.background, 0x203040);
        assert_eq!(theme.palette.ansi[1], Some(0x123456));
        assert_eq!(theme.palette.cursor, Some(0xffff00));
        assert!(parse_warp(&yaml.replace("#123456", "#0"), "Test", String::new()).is_err());
        assert!(
            parse_warp(
                "background: &a '#000000'\nforeground: *a",
                "Test",
                String::new()
            )
            .is_err()
        );
    }

    #[test]
    fn telar_default_fallback_is_solid() {
        let prefs = Preferences {
            active: "classic:missing".into(),
            ..Preferences::default()
        };
        let effective = prefs.resolve(&Config::default(), &builtins());
        assert!(effective.is_default);
        assert_eq!(effective.config.background.hex(), 0x161820);
        assert_eq!(effective.config.background_opacity, 1.0);
    }

    #[test]
    fn primary_theme_is_opaque_and_legacy_blur_preference_is_preserved() {
        let catalog = builtins();
        let baseline = Config::default();
        assert_eq!(Preferences::default().blur, WindowBlur::Off);
        let mut prefs = Preferences::decode(r#"{"active":"telar:default"}"#).unwrap();
        assert_eq!(prefs.blur, WindowBlur::FollowTheme);
        assert_eq!(prefs.active, GHOSTTY);
        assert_eq!(
            prefs.resolve(&baseline, &catalog).config.background_opacity,
            1.0
        );

        prefs.blur = WindowBlur::On;
        assert_eq!(
            prefs.resolve(&baseline, &catalog).config.background_opacity,
            0.82
        );
        prefs.active = "classic:rose-pine-dawn".into();
        let light = prefs.resolve(&baseline, &catalog);
        assert_eq!(light.config.background_opacity, 0.82);
        assert_eq!(light.config.background.hex(), 0xfaf4ed);
        prefs.blur_radius = 64;
        assert_eq!(
            prefs.resolve(&baseline, &catalog).config.background_opacity,
            0.82
        );
        prefs.window_opacity = 1;
        assert_eq!(
            prefs.resolve(&baseline, &catalog).config.background_opacity,
            0.01
        );
        prefs.window_opacity = 100;
        assert_eq!(
            prefs.resolve(&baseline, &catalog).config.background_opacity,
            1.0
        );
        let store = Store::in_memory().unwrap();
        prefs.save(&store).unwrap();
        assert_eq!(Preferences::load(&store).0.blur_radius, 64);
        assert_eq!(Preferences::load(&store).0.window_opacity, 100);
        let migrated = Preferences::decode(r#"{"blur":"on","blur_amount":7}"#).unwrap();
        assert_eq!(migrated.custom_opacity(), 0.58);
    }

    #[test]
    fn command_block_style_defaults_to_disabled_and_persists_manual_choice() {
        assert_eq!(
            Preferences::default().block_style,
            telarterm_term::blocks::Style::Disabled
        );
        let prefs = Preferences::decode(r#"{"block_style":"powerlevel10k"}"#).unwrap();
        assert_eq!(prefs.block_style, telarterm_term::blocks::Style::Capsule);
        let value = serde_json::to_string(&prefs).unwrap();
        assert_eq!(
            Preferences::decode(&value).unwrap().block_style,
            telarterm_term::blocks::Style::Capsule
        );
    }

    #[test]
    fn preferences_round_trip_and_fallback() {
        let store = Store::in_memory().unwrap();
        let mut p = Preferences {
            active: "missing".into(),
            ..Default::default()
        };
        let orig = p.resolve(&Config::default(), &[]);
        assert_eq!(orig.config.background.hex(), 0x161820);
        let catalog = builtins();
        p.select(catalog[0].clone());
        p.select(catalog[0].clone());
        p.agents.insert("claude".into(), 0x123456);
        p.save(&store).unwrap();
        let (loaded, warning) = Preferences::load(&store);
        assert!(warning.is_none());
        assert_eq!(loaded.agents, p.agents);
        assert_eq!(loaded.imported.len(), 1);
        assert_eq!(
            loaded
                .resolve(&Config::default(), &[])
                .config
                .background
                .hex(),
            catalog[0].palette.background
        );
        assert!(
            Preferences {
                active: "missing".into(),
                ..Default::default()
            }
            .resolve(&Config::default(), &[])
            .is_default
        );
    }
}
