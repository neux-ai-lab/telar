//! Icon and colour of a file, from its name: what it is, at a glance.
use super::*;

/// Icon path and colour for a file name.
fn icon_of(name: &str) -> (&'static str, u32) {
    let name = name.to_lowercase();
    let extension = name.rsplit_once('.').map_or("", |(_, ext)| ext);
    match (name.as_str(), extension) {
        ("cargo.toml", _) | (_, "rs") => (icons::LANG_RUST, ui::orange()),
        ("dockerfile", _) | (_, "dockerfile") => (icons::LANG_DOCKER, ui::blue()),
        ("makefile" | "justfile", _) => (icons::TERMINAL, ui::green()),
        (_, "lock") | ("package-lock.json" | "pnpm-lock.yaml" | "go.sum", _) => {
            (icons::LOCK, ui::muted())
        }
        (_, "tsx" | "jsx") => (icons::LANG_REACT, ui::blue()),
        (_, "ts" | "mts" | "cts") => (icons::LANG_TYPESCRIPT, ui::blue()),
        (_, "js" | "mjs" | "cjs") => (icons::LANG_JAVASCRIPT, ui::orange()),
        (_, "py" | "pyi") => (icons::LANG_PYTHON, ui::blue()),
        (_, "go") => (icons::LANG_GO, ui::blue()),
        (_, "html" | "htm") => (icons::LANG_HTML, ui::orange()),
        (_, "css" | "scss" | "less") => (icons::LANG_CSS, ui::purple()),
        (_, "md" | "mdx" | "markdown") => (icons::LANG_MARKDOWN, ui::blue()),
        (_, "json" | "jsonc" | "json5") => (icons::BRACES, ui::orange()),
        (_, "toml" | "yaml" | "yml" | "ini" | "conf" | "cfg" | "plist" | "env") => {
            (icons::SETTINGS, ui::muted())
        }
        (_, "sh" | "bash" | "zsh" | "fish" | "ps1") => (icons::TERMINAL, ui::green()),
        (_, "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "ico" | "icns" | "bmp") => {
            (icons::IMAGE, ui::purple())
        }
        (_, "sql" | "db" | "sqlite") => (icons::DATABASE, ui::purple()),
        (
            _,
            "c" | "h" | "cc" | "cpp" | "hpp" | "java" | "kt" | "swift" | "rb" | "php" | "lua"
            | "zig" | "cs" | "dart" | "ex" | "exs" | "hs" | "scala" | "scm" | "vue" | "svelte"
            | "astro" | "m" | "mm",
        ) => (icons::FILE_CODE, ui::purple()),
        (_, "txt" | "log" | "rst" | "pdf") | ("license" | "notice" | "readme", _) => {
            (icons::FILE_TEXT, ui::muted())
        }
        // `.gitignore` and the rest of the dotfiles.
        _ if name.starts_with(".git") => (icons::GIT_BRANCH, ui::orange()),
        _ if name.starts_with('.') => (icons::SETTINGS, ui::muted()),
        _ => (icons::FILE, ui::muted()),
    }
}

/// The icon of a file; `dim` for the ones Git ignores.
pub(super) fn file_icon(name: &str, dim: bool) -> Svg {
    let (path, color) = icon_of(name);
    icon(path, 14., c(if dim { ui::faint() } else { color }))
}

pub(super) fn folder_icon(open: bool, dim: bool) -> Svg {
    let path = if open {
        icons::FOLDER_OPEN
    } else {
        icons::FOLDER
    };
    icon(path, 14., c(if dim { ui::faint() } else { ui::blue() }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::AssetSource;

    #[test]
    fn names_and_extensions_pick_an_embedded_icon() {
        for (name, path) in [
            ("main.rs", icons::LANG_RUST),
            ("Cargo.toml", icons::LANG_RUST),
            ("Cargo.lock", icons::LOCK),
            ("README.md", icons::LANG_MARKDOWN),
            ("app.test.tsx", icons::LANG_REACT),
            ("Dockerfile", icons::LANG_DOCKER),
            (".gitignore", icons::GIT_BRANCH),
            ("LICENSE", icons::FILE_TEXT),
            ("query.sql", icons::DATABASE),
            ("a.c", icons::FILE_CODE),
            ("data.json", icons::BRACES),
            ("page.html", icons::LANG_HTML),
            ("a.css", icons::LANG_CSS),
            ("a.go", icons::LANG_GO),
            ("a.py", icons::LANG_PYTHON),
            ("a.js", icons::LANG_JAVASCRIPT),
            ("a.ts", icons::LANG_TYPESCRIPT),
            ("unknown", icons::FILE),
        ] {
            assert_eq!(icon_of(name).0, path, "{name}");
            assert!(crate::assets::Assets.load(path).unwrap().is_some());
        }
        assert!(
            crate::assets::Assets
                .load(icons::FOLDER_OPEN)
                .unwrap()
                .is_some()
        );
    }
}
