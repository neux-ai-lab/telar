//! Reads the user's Ghostty configuration (and its theme) so Telar looks and feels the same.
//!
//! Supported keys: theme, background, foreground, palette, cursor-color, cursor-text,
//! selection-background, selection-foreground, font-family, font-size, background-opacity,
//! window-padding-x/y, cursor-style, cursor-style-blink, command, copy-on-select,
//! config-file. Keyboard settings (`keybind`, `macos-option-as-alt`) are deliberately ignored.

use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub fn parse(s: &str) -> Option<Rgb> {
        let h = s.trim().trim_matches('"').trim_start_matches('#');
        let v = match h.len() {
            6 => u32::from_str_radix(h, 16).ok()?,
            3 => {
                let x = u32::from_str_radix(h, 16).ok()?;
                let (r, g, b) = ((x >> 8) & 0xf, (x >> 4) & 0xf, x & 0xf);
                (r * 17) << 16 | (g * 17) << 8 | (b * 17)
            }
            _ => return None,
        };
        Some(Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
    }
    pub fn hex(self) -> u32 {
        (self.0 as u32) << 16 | (self.1 as u32) << 8 | self.2 as u32
    }
    /// Linear mix: t=0 → self, t=1 → other.
    pub fn mix(self, o: Rgb, t: f32) -> Rgb {
        let m = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
        Rgb(m(self.0, o.0), m(self.1, o.1), m(self.2, o.2))
    }
    pub fn luminance(self) -> f32 {
        (0.2126 * self.0 as f32 + 0.7152 * self.1 as f32 + 0.0722 * self.2 as f32) / 255.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CursorStyle {
    #[default]
    Block,
    Bar,
    Underline,
    BlockHollow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum OptionAsAlt {
    /// Option types special characters (macOS default).
    #[default]
    Off,
    /// Option is Alt/Meta.
    On,
    /// Only one side is Alt. The other side still types characters such as @ or #.
    OneSide,
}

/// Effective settings (theme + config applied, Telar defaults for the rest).
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub font_family: String,
    pub font_size: f32,
    pub background: Rgb,
    pub foreground: Rgb,
    /// ANSI 0..=15 (missing entries fall back to Telar's defaults).
    pub palette: [Option<Rgb>; 16],
    pub cursor_color: Option<Rgb>,
    pub cursor_text: Option<Rgb>,
    pub selection_background: Option<Rgb>,
    pub selection_foreground: Option<Rgb>,
    pub background_opacity: f32,
    pub padding_x: f32,
    pub padding_y: f32,
    pub cursor_style: CursorStyle,
    pub cursor_blink: bool,
    /// Shell command (program, args). `None` = login shell.
    pub command: Option<(String, Vec<String>)>,
    pub copy_on_select: bool,
    pub theme_name: Option<String>,
    /// Files that were read, for display.
    pub sources: Vec<PathBuf>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            font_family: "Menlo".into(),
            font_size: 13.0,
            background: Rgb(0x1e, 0x1e, 0x2e),
            foreground: Rgb(0xcd, 0xd6, 0xf4),
            palette: [None; 16],
            cursor_color: None,
            cursor_text: None,
            selection_background: None,
            selection_foreground: None,
            background_opacity: 1.0,
            padding_x: 8.0,
            padding_y: 4.0,
            cursor_style: CursorStyle::Block,
            cursor_blink: false,
            command: None,
            copy_on_select: false,
            theme_name: None,
            sources: vec![],
        }
    }
}

/// Raw `key = value` entries in file order (keys may repeat).
fn parse_entries(src: &str) -> Vec<(String, String)> {
    src.lines()
        .filter_map(|l| {
            let l = l.trim();
            if l.is_empty() || l.starts_with('#') {
                return None;
            }
            let (k, v) = l.split_once('=')?;
            let v = v.trim();
            let v = v
                .strip_prefix('"')
                .and_then(|x| x.strip_suffix('"'))
                .unwrap_or(v);
            Some((k.trim().to_string(), v.to_string()))
        })
        .collect()
}

fn expand_home(p: &str) -> PathBuf {
    match p.strip_prefix("~/") {
        Some(rest) => dirs::home_dir().unwrap_or_default().join(rest),
        None => PathBuf::from(p),
    }
}

/// Default Ghostty config locations, in load order (later wins).
pub fn ghostty_config_paths() -> Vec<PathBuf> {
    let home = dirs::home_dir().unwrap_or_default();
    let xdg = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"));
    vec![
        xdg.join("ghostty").join("config"),
        home.join("Library/Application Support/com.mitchellh.ghostty/config"),
    ]
}

pub fn theme_dirs() -> Vec<PathBuf> {
    let home = dirs::home_dir().unwrap_or_default();
    let xdg = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"));
    vec![
        xdg.join("ghostty").join("themes"),
        PathBuf::from("/Applications/Ghostty.app/Contents/Resources/ghostty/themes"),
        home.join("Applications/Ghostty.app/Contents/Resources/ghostty/themes"),
    ]
}

/// Collect entries from `path`, following `config-file` includes (`?path` = optional).
fn collect(path: &Path, out: &mut Vec<(String, String)>, sources: &mut Vec<PathBuf>, depth: usize) {
    if depth > 8 {
        return;
    }
    let Ok(src) = std::fs::read_to_string(path) else {
        return;
    };
    sources.push(path.to_path_buf());
    let mut includes = vec![];
    for (k, v) in parse_entries(&src) {
        if k == "config-file" {
            let p = expand_home(v.trim_start_matches('?'));
            let p = if p.is_relative() {
                path.parent().unwrap_or(Path::new("/")).join(p)
            } else {
                p
            };
            includes.push(p);
        } else {
            out.push((k, v));
        }
    }
    // Ghostty loads config-file includes after the file itself.
    for inc in includes {
        collect(&inc, out, sources, depth + 1);
    }
}

fn resolve_theme(name: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    // "light:A,dark:B" → dark variant (Telar is dark-first).
    let name = if name.contains(':') {
        name.split(',')
            .filter_map(|p| p.split_once(':'))
            .find(|(k, _)| k.trim() == "dark")
            .map(|(_, v)| v.trim())
            .unwrap_or(name)
    } else {
        name
    };
    let p = expand_home(name);
    if p.is_absolute() {
        return p.exists().then_some(p);
    }
    dirs.iter().map(|d| d.join(name)).find(|p| p.is_file())
}

fn valid_padding(value: &str) -> Option<f32> {
    value
        .split(',')
        .next()?
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite() && (0.0..=256.0).contains(v))
}

impl Config {
    /// Parse a bundled Ghostty color palette, without applying behavior or file includes.
    pub fn from_color_theme(src: &str) -> Self {
        let mut config = Self::default();
        for (key, value) in parse_entries(src) {
            if matches!(
                key.as_str(),
                "background"
                    | "foreground"
                    | "palette"
                    | "cursor-color"
                    | "cursor-text"
                    | "selection-background"
                    | "selection-foreground"
            ) {
                config.apply(&key, &value);
            }
        }
        config
    }

    /// Load the user's Ghostty config. Never fails: missing files give Telar defaults.
    pub fn load() -> Self {
        Self::load_from(&ghostty_config_paths(), &theme_dirs())
    }

    pub fn load_from(paths: &[PathBuf], theme_dirs: &[PathBuf]) -> Self {
        let mut entries = vec![];
        let mut sources = vec![];
        for p in paths {
            collect(p, &mut entries, &mut sources, 0);
        }
        let mut cfg = Config {
            sources,
            ..Config::default()
        };
        // The theme goes first; explicit colors in the config override it.
        if let Some(theme) = entries
            .iter()
            .rev()
            .find(|(k, _)| k == "theme")
            .map(|(_, v)| v.clone())
        {
            cfg.theme_name = Some(theme.clone());
            if let Some(tp) = resolve_theme(&theme, theme_dirs)
                && let Ok(src) = std::fs::read_to_string(&tp)
            {
                cfg.sources.push(tp);
                for (k, v) in parse_entries(&src) {
                    cfg.apply(&k, &v);
                }
            }
        }
        let mut fonts_seen = false;
        for (k, v) in &entries {
            if k == "font-family" {
                // Repeated font-family adds fallbacks; the first one is the primary font.
                if !fonts_seen && !v.is_empty() {
                    cfg.font_family = v.clone();
                    fonts_seen = true;
                }
                continue;
            }
            cfg.apply(k, v);
        }
        cfg
    }

    fn apply(&mut self, k: &str, v: &str) {
        let color = || Rgb::parse(v);
        let flag = || matches!(v.trim(), "true" | "clipboard" | "");
        match k {
            "background" => self.background = color().unwrap_or(self.background),
            "foreground" => self.foreground = color().unwrap_or(self.foreground),
            "cursor-color" => self.cursor_color = color().or(self.cursor_color),
            "cursor-text" => self.cursor_text = color().or(self.cursor_text),
            "selection-background" => {
                self.selection_background = color().or(self.selection_background)
            }
            "selection-foreground" => {
                self.selection_foreground = color().or(self.selection_foreground)
            }
            "palette" => {
                if let Some((i, c)) = v.split_once('=')
                    && let (Ok(i), Some(c)) = (i.trim().parse::<usize>(), Rgb::parse(c))
                    && i < 16
                {
                    self.palette[i] = Some(c);
                }
            }
            "font-size" => {
                if let Ok(size) = v.parse::<f32>()
                    && size.is_finite()
                    && (4.0..=256.0).contains(&size)
                {
                    self.font_size = size;
                }
            }
            "background-opacity" => {
                self.background_opacity = v
                    .parse::<f32>()
                    .ok()
                    .filter(|x| x.is_finite())
                    .map(|x| x.clamp(0.0, 1.0))
                    .unwrap_or(self.background_opacity)
            }
            "window-padding-x" => self.padding_x = valid_padding(v).unwrap_or(self.padding_x),
            "window-padding-y" => self.padding_y = valid_padding(v).unwrap_or(self.padding_y),
            "cursor-style" => {
                self.cursor_style = match v {
                    "bar" => CursorStyle::Bar,
                    "underline" => CursorStyle::Underline,
                    "block_hollow" => CursorStyle::BlockHollow,
                    _ => CursorStyle::Block,
                }
            }
            "cursor-style-blink" => self.cursor_blink = v == "true",
            "command" => {
                let mut parts = v.split_whitespace().map(String::from);
                self.command = parts.next().map(|p| (p, parts.collect()));
            }
            "copy-on-select" => self.copy_on_select = v != "false" && flag(),
            _ => {}
        }
    }

    pub fn is_dark(&self) -> bool {
        self.background.luminance() < 0.5
    }

    /// The UI palette derived from the terminal colors.
    pub fn ui(&self) -> UiPalette {
        UiPalette::derive(self)
    }
}

/// Colors for Telar's chrome (sidebar, tabs...), derived from the terminal theme.
#[derive(Clone, Debug)]
pub struct UiPalette {
    pub crust: u32,
    pub mantle: u32,
    pub base: u32,
    pub surface0: u32,
    pub surface1: u32,
    pub surface2: u32,
    pub overlay0: u32,
    pub subtext0: u32,
    pub text: u32,
    pub blue: u32,
    pub lavender: u32,
    pub green: u32,
    pub yellow: u32,
    pub peach: u32,
    pub red: u32,
    pub mauve: u32,
    pub teal: u32,
    pub accents: [u32; 8],
    pub opacity: f32,
}

impl UiPalette {
    fn derive(c: &Config) -> Self {
        let bg = c.background;
        let fg = c.foreground;
        let black = Rgb(0, 0, 0);
        let pal = |i: usize, fallback: Rgb| c.palette[i].unwrap_or(fallback);
        let red = pal(1, Rgb(0xf3, 0x8b, 0xa8));
        let green = pal(2, Rgb(0xa6, 0xe3, 0xa1));
        let yellow = pal(3, Rgb(0xf9, 0xe2, 0xaf));
        let blue = pal(4, Rgb(0x89, 0xb4, 0xfa));
        let mauve = pal(5, Rgb(0xcb, 0xa6, 0xf7));
        let teal = pal(6, Rgb(0x94, 0xe2, 0xd5));
        let peach = red.mix(yellow, 0.5);
        let lavender = pal(12, blue).mix(mauve, 0.3);
        let s = |t: f32| bg.mix(fg, t).hex();
        Self {
            crust: bg.mix(black, 0.35).hex(),
            mantle: bg.mix(fg, 0.025).hex(),
            base: bg.hex(),
            surface0: s(0.10),
            surface1: s(0.18),
            surface2: s(0.28),
            overlay0: s(0.45),
            subtext0: s(0.72),
            text: fg.hex(),
            blue: blue.hex(),
            lavender: lavender.hex(),
            green: green.hex(),
            yellow: yellow.hex(),
            peach: peach.hex(),
            red: red.hex(),
            mauve: mauve.hex(),
            teal: teal.hex(),
            accents: [blue, mauve, peach, green, teal, yellow, red, lavender].map(Rgb::hex),
            opacity: c.background_opacity,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_nonfinite_and_invalid_geometry() {
        for value in ["NaN", "inf", "-inf", "-1", "0", "99999999"] {
            let mut config = Config::default();
            config.apply("font-size", value);
            assert_eq!(config.font_size, Config::default().font_size);
        }
        for value in ["NaN", "inf", "-1", "99999999"] {
            let mut config = Config::default();
            config.apply("window-padding-x", value);
            config.apply("window-padding-y", value);
            assert_eq!(config.padding_x, Config::default().padding_x);
            assert_eq!(config.padding_y, Config::default().padding_y);
        }
        let mut config = Config::default();
        config.apply("background-opacity", "NaN");
        assert_eq!(config.background_opacity, 1.0);
    }

    #[test]
    fn user_like_config() {
        let dir = tempfile::tempdir().unwrap();
        let themes = dir.path().join("themes");
        std::fs::create_dir(&themes).unwrap();
        std::fs::write(
            themes.join("Rose Pine"),
            "palette = 1=#eb6f92\npalette = 4=#9ccfd8\nbackground = #191724\nforeground = #e0def4\ncursor-color = #e0def4\nselection-background = #403d52\n",
        )
        .unwrap();
        let cfg_path = dir.path().join("config");
        std::fs::write(
            &cfg_path,
            "# comment\nfont-family = IosevkaTerm NF\nfont-family = Symbols\nfont-size = 14\ncommand = /opt/homebrew/bin/fish --login\nbackground-opacity = 0.95\nwindow-padding-x = 10\nwindow-padding-y = 10\ncursor-style = block\ncopy-on-select = clipboard\nmacos-option-as-alt = left\nkeybind = shift+enter=text:\\x1b\\r\nkeybind = cmd+t=text:\\x02c\nkeybind = cmd+t=unbind\nkeybind = alt+v=new_split:right\ntheme = Rose Pine\nbackground = #0b0a10\nconfig-file = ?extra\n",
        )
        .unwrap();
        std::fs::write(dir.path().join("extra"), "font-size = 15\n").unwrap();

        let c = Config::load_from(&[cfg_path], &[themes]);
        assert_eq!(c.font_family, "IosevkaTerm NF");
        assert_eq!(c.font_size, 15.0, "config-file include wins");
        assert_eq!(
            c.background,
            Rgb(0x0b, 0x0a, 0x10),
            "explicit background overrides theme"
        );
        assert_eq!(c.foreground, Rgb(0xe0, 0xde, 0xf4));
        assert_eq!(c.palette[1], Some(Rgb(0xeb, 0x6f, 0x92)));
        assert_eq!(c.selection_background, Some(Rgb(0x40, 0x3d, 0x52)));
        assert_eq!(
            c.command,
            Some(("/opt/homebrew/bin/fish".into(), vec!["--login".into()]))
        );
        assert_eq!(c.background_opacity, 0.95);
        assert_eq!((c.padding_x, c.padding_y), (10.0, 10.0));
        assert!(c.copy_on_select);
        assert_eq!(c.sources.len(), 3);
        assert!(c.is_dark());
        let ui = c.ui();
        assert_eq!(ui.base, 0x0b0a10);
        assert_eq!(ui.red, 0xeb6f92);
    }

    #[test]
    fn ghostty_keyboard_settings_do_not_change_config() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config");
        let visual = "font-family = IosevkaTerm NF\nfont-size = 14\nbackground = #0b0a10\n";
        std::fs::write(&path, visual).unwrap();
        let baseline = Config::load_from(std::slice::from_ref(&path), &[]);
        let keyboard = r#"
macos-option-as-alt = left
keybind = shift+enter=text:\x1b\r
keybind = cmd+t=text:\x02c
keybind = ctrl+tab=text:\x02n
keybind = alt+v=new_split:right
keybind = cmd+d=unbind
keybind = all:ctrl+c=text:overridden
config-file = keyboard-extra
"#;
        std::fs::write(
            dir.path().join("keyboard-extra"),
            "keybind = enter=text:wrong\nmacos-option-as-alt = true\n",
        )
        .unwrap();
        std::fs::write(&path, format!("{visual}{keyboard}")).unwrap();
        let mut imported = Config::load_from(std::slice::from_ref(&path), &[]);
        // Included files remain tracked, even when they only contain ignored settings.
        assert_eq!(imported.sources.len(), 2);
        imported.sources = baseline.sources.clone();
        assert_eq!(imported, baseline);
    }

    #[test]
    fn missing_config_gives_defaults() {
        let c = Config::load_from(&[PathBuf::from("/nonexistent/x")], &[]);
        assert_eq!(c.font_family, "Menlo");
        assert!(c.sources.is_empty());
    }

    #[test]
    fn theme_light_dark_pair() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("Night"), "background = #000000\n").unwrap();
        assert_eq!(
            resolve_theme("light:Day,dark:Night", &[dir.path().into()]),
            Some(dir.path().join("Night"))
        );
    }
}
