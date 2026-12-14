//! Embedded SVG icons, including Lucide icons (see assets/icons/LICENSE-lucide),
//! served to GPUI's `svg()` element.
use std::borrow::Cow;

use gpui::{AssetSource, SharedString};

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        const ICONS: &[(&str, &[u8])] = &[
            $((concat!("icons/", $name, ".svg"), include_bytes!(concat!("../../../assets/icons/", $name, ".svg")))),*
        ];
    };
}

icons!(
    "plus",
    "house",
    "arrow-up",
    "check",
    "message-square",
    "claude",
    "codex",
    "opencode",
    "chevron-down",
    "layout-grid",
    "layout-dashboard",
    "chevrons-up-down",
    "columns-2",
    "bot",
    "search",
    "settings",
    "palette",
    "terminal",
    "folder",
    "x",
    "git-branch",
    "square-terminal",
    "git-fork",
    "git-branch-plus",
    "trash",
    "code",
    "database",
    "cloud",
    "server",
    "globe",
    "bug",
    "rocket",
    "zap",
    "star",
    "file",
    "image",
    "circle",
    "copy",
    "rotate-cw",
    "square",
    "coffee",
);

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        Ok(ICONS
            .iter()
            .find(|(p, _)| *p == path)
            .map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(ICONS
            .iter()
            .filter(|(p, _)| p.starts_with(path))
            .map(|(p, _)| SharedString::from(*p))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_is_an_svg() {
        for (path, bytes) in ICONS {
            assert!(Assets.load(path).unwrap().is_some());
            assert!(
                std::str::from_utf8(bytes).unwrap().starts_with("<svg"),
                "{path}"
            );
        }
        assert!(Assets.load("icons/missing.svg").unwrap().is_none());
    }
}
