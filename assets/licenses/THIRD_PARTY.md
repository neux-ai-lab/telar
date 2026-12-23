# Third-party components

Telar is Apache-2.0. The composer's completion engine uses these components; all
licenses are compatible with distributing Telar under Apache-2.0.

| Component | Use | License | Notes |
|---|---|---|---|
| [carapace-bin](https://github.com/carapace-sh/carapace-bin) 1.8.5 | Sidecar executable (`carapace`) for subcommand, flag and argument completions | MIT | Separate process, never linked. Pinned with SHA-256 in `scripts/carapace.lock`; `scripts/fetch-carapace.sh` installs `LICENSE-carapace` next to it, and bundles must ship that file. |
| [nucleo-matcher](https://github.com/helix-editor/nucleo) | Fuzzy matching and ranking | MPL-2.0 | File-level copyleft, used unmodified from crates.io; Telar's own files stay Apache-2.0. Modifications to nucleo files would have to be published under MPL-2.0. |
| [tree-sitter](https://github.com/tree-sitter/tree-sitter) / [tree-sitter-bash](https://github.com/tree-sitter/tree-sitter-bash) | Composer syntax highlighting | MIT | |
| [ignore](https://crates.io/crates/ignore) | Directory listing with `.gitignore` rules | MIT / Unlicense | |
| [which](https://crates.io/crates/which) | Executable resolution for command validity | MIT | |
| [shell-words](https://crates.io/crates/shell-words) | Alias tokenization, quoting tests | MIT / Apache-2.0 | |
| [unicode-segmentation](https://crates.io/crates/unicode-segmentation) | Grapheme-aware cursor movement | MIT / Apache-2.0 | |
| [rusqlite](https://github.com/rusqlite/rusqlite) (bundled SQLite) | Command history persistence | MIT (SQLite: public domain) | |
| [Lucide](https://lucide.dev) icons | UI icons | ISC | See `assets/icons/LICENSE-lucide`. |
| [Simple Icons](https://simpleicons.org) 13.0.0 | Language logos of the file lists (`assets/icons/lang-*.svg`) | CC0-1.0 | The logos remain trademarks of their owners. |
| [tree-sitter-md](https://github.com/tree-sitter-grammars/tree-sitter-markdown) | Markdown colours in the file viewer | MIT | |
| [tree-sitter-toml-ng](https://crates.io/crates/tree-sitter-toml-ng), [-yaml](https://crates.io/crates/tree-sitter-yaml), [-html](https://crates.io/crates/tree-sitter-html), [-css](https://crates.io/crates/tree-sitter-css), [-go](https://crates.io/crates/tree-sitter-go) | TOML, YAML, HTML, CSS and Go colours in the file viewer | MIT | |
