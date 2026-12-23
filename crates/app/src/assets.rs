//! Embedded SVG icons: Lucide (see assets/icons/LICENSE-lucide) and, for the
//! `lang-*` logos, Simple Icons (CC0),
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
    "chevron-right",
    "inbox",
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
    "braces",
    "file-code",
    "file-text",
    "folder-open",
    "lock",
    "maximize-2",
    "minimize-2",
    "lang-css",
    "lang-docker",
    "lang-go",
    "lang-html",
    "lang-javascript",
    "lang-markdown",
    "lang-python",
    "lang-react",
    "lang-rust",
    "lang-typescript",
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
