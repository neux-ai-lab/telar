# Telar — Development

An AI-first terminal for managing coding agents (Claude Code, Codex, opencode, Gemini, Aider…) in workspaces and Git worktrees. Rust + GPUI, macOS.

## Run

```sh
cargo run -p telarterm-app --bin telar
```

## Keyboard shortcuts

| Shortcut | Action |
|---|---|
| ⌘T | New terminal in the active terminal's directory |
| ⌘W | Close terminal |
| ⌘D | Split right (up to 3 panes) |
| ⌘⇧] / ⌘⇧[ · ⌃Tab | Next / previous tab |
| ⌘⌥↓ / ⌘⌥↑ | Next / previous workspace |
| ⌘N | New workspace |
| ⌘O | Open a folder in a new terminal |
| ⌘C / ⌘V / ⌘K | Copy selection / paste / clear |

Double-click a terminal or workspace name to rename it.

## Ghostty appearance

At startup, Telar reads your Ghostty configuration, including `config-file` includes and the theme, from `~/.config/ghostty/config` (or `$XDG_CONFIG_HOME/ghostty/config`) and, on macOS, `~/Library/Application Support/com.mitchellh.ghostty/config`.

Font family and size, ANSI colors, background and foreground, selection, cursor, and padding are imported. Sidebar and tab colors are derived from the same theme. Explicit colors override theme colors. Restart Telar to pick up changes.

Telar overrides Ghostty's opacity with native background blur and `0.9` (90%) opacity. macOS controls the blur; `0.9` is opacity, not a blur radius.

**`keybind` and `macos-option-as-alt` are not imported.** Telar keeps its own shortcuts without forwarding combinations to tmux. Ghostty's configuration is never modified. Shaders and all Ghostty-specific window settings are not reproduced.

## How it works

- **Workspaces:** named groups of terminals, not folders. The sidebar groups terminals by repository → worktree using their current working directories. Terminals outside a repository appear under “Other folders”. The repository's + button creates a worktree at `<repo>.worktrees/<branch>`.
- **Persistence:** restarting restores open workspaces, terminal directories, names, and pane layouts—not running processes. Closing a workspace saves it for reopening under “Closed”; deleting removes it permanently.
- **Agent detection:** foreground PTY process (`tcgetpgrp`) plus `crates/agents/src/agents.toml`. Add or override agents in `~/.config/telar/agents.toml`.
- **Agent state:** hooks (`telar-hook`) are the source of truth. Screen heuristics are used without hooks. Install hooks from the sidebar footer; installation asks for confirmation and saves a `.telar-backup`.
- **Ports:** listening TCP ports are discovered in each terminal's process tree. A terminal serving a port moves to the “Ports” section.
- **Data:** `~/Library/Application Support/Telar/` contains `telar.db` and `telar.sock`. Override with `TELAR_DATA_DIR` for testing.

## Crates

`app` (UI) · `config` (Ghostty appearance) · `term` (PTY + rendering) · `sys` (processes/ports) · `agents` · `hooks` (including `telar-hook`) · `workspace` (SQLite + Git)

## Temporary branding

`assets/banner.png` is the README banner. `assets/logo.png` is the temporary app logo, and `assets/Telar.icns` is its macOS icon export for future app bundling. Running the bare Cargo binary does not install a custom Dock icon. Generation prompts are in `assets/PROMPTS.md`.
