# Telar — Development

An AI-first terminal for managing coding agents (Claude Code, Codex, opencode, Gemini, Aider…) in workspaces and Git worktrees. Rust + GPUI, macOS.

## Run

```sh
scripts/fetch-carapace.sh            # once: pinned Carapace sidecar → target/debug/
cargo run -p telarterm-app --bin telar
```

To run a development instance alongside the installed production app, use the
separate binary and profile:

```sh
cargo run -p telarterm-app --bin telar-dev
```

`telar-dev` stores its database, lock, hook socket, and other app data in
`~/Library/Application Support/Telar Development`, so it does not contend with
production's `Telar` profile. An explicit `TELAR_DATA_DIR` still overrides this.
Build both executables with `cargo build -p telarterm-app --bins`.

`scripts/fetch-carapace.sh release` installs it for release builds. Without the sidecar, Telar still completes commands, paths, variables, aliases, agents and history; the menu notes that Carapace is missing. The release bundle places `carapace` and `telar-hook` next to `telar` in `Contents/MacOS`, with licenses in `Contents/Resources/Licenses`. `TELAR_CARAPACE=/path/to/carapace` overrides the location; a globally installed `carapace` is never used.

## Keyboard shortcuts

| Shortcut | Action |
|---|---|
| ⌘T | New terminal in the active terminal's directory |
| ⌘W | Close terminal |
| ⌘-click × | Close a terminal without confirming; stops what runs in it |
| ⌘D | Split right (up to 3 panes) |
| ⌘⇧] / ⌘⇧[ · ⌃Tab | Next / previous tab |
| ⌘⌥↓ / ⌘⌥↑ | Next / previous workspace |
| ⌘N | New workspace |
| ⌘O | Open a folder in a new terminal |
| ⌘C / ⌘V / ⌘K | Copy selection / paste / clear |
| ⌘⇧P | Open commands |
| ⌘, | Open or close Settings |
| ⌘⌥B / ⌘⌥I | Toggle sidebar / agent inspector |
| ⌘J / ⌘⇧J | Toggle the file viewer / show the file full size (Esc brings the terminals back) |
| ⌘⇧I | Toggle raw shell input (keys go straight to the shell prompt: native completion, vi-mode) |

### Composer completions

The composer shows the current directory and Git branch as badges above the command line, along with a **Worktree** badge when the terminal is in a linked worktree.
It also detects Rust, Node.js, Python, and Go from markers in the nearest project. Telar saves runtime names by workspace and directory so the composer can show a reference before the next shell finishes starting. A new terminal checks the project and its own versions in the background once it reaches its first prompt; directory or PATH changes trigger a new check, not a timer. Versions are not shared between terminals or saved to disk. Deleting a workspace deletes its references; closing and reopening it preserves them. Hover over **+N** to see additional runtimes. No prompt engine is required.

| Key | Action |
|---|---|
| Tab | Open the list of completion choices without changing the draft |
| ⌃Space or ⇧Tab (menu closed) | Show completion choices without changing the draft |
| ↑ / ↓ · ⌃P / ⌃N · ⇧Tab | Move in the menu |
| Enter | Menu open: run the highlighted item when it is runnable (checkout, `cd`, scripts, hosts, `kill`), else complete it; otherwise send to the terminal |
| ⌥Enter | Secondary action of the highlighted item (open as worktree, run in a new terminal, open in Zed, `RUST_LOG=debug`, go to terminal) |
| ⌘. · ← | Toggle the detail panel, or close it with ←. Hovering for 500 ms also opens it |
| ⌘I or ✦ | Switch the composer between Command and AI mode (AI mode sends the prompt to the first installed agent, e.g. `claude '…'`) |
| Esc | Close the detail panel first, then close the menu |
| → | Insert the selected menu item or accept the inline suggestion without running it |
| End · ⌥→ | Accept the inline suggestion at end of line · accept one word |
| ↑ / ↓ (empty draft) | Browse history |
| ⌃R | Search history |
| ⌃C | Clear the draft (empty draft: send ⌃C to the shell) |

The detail panel opens by default with the completion menu once a suggestion is selected. Use **Hide details** or **Details** in the footer to toggle it, or click outside the menu to dismiss both. Even a single match is shown when opening the menu with Tab. Press → to accept it; accepting a directory lets you keep drilling down.

Ghost text prefers a whole-line history match (same directory, frequent, recent and successful runs rank higher), then the top completion. Sources: commands on the session's PATH and builtins, aliases, `$VARIABLES` (names only), paths (`.gitignore`d entries last), Carapace subcommands/flags/values, agent CLIs from `agents.toml` (`[agent.completions]`) and resumable Claude sessions (`claude --resume <Tab>`). Commands are highlighted green/red by whether they exist in that terminal's session; flags, quoted strings, variables, paths, and shell operators use distinct theme-aware colors. `TELAR_DEBUG_COMPLETE=1` prints per-provider timings to stderr.

Double-click a terminal or workspace name to rename it. Right-click a workspace tab, an open row in the grouped workspace selector, or the workspace header for workspace actions and appearance. A color swatch is the default marker; the icon picker can replace it with a bundled [Lucide](https://github.com/lucide-icons/lucide/tree/0.468.0/icons) SVG. Existing workspace icon selections are preserved.

Drag workspace tabs, open workspace selector rows, or sidebar rows to reorder them before or after a sibling. A terminal parent carries its worktree rows; worktree rows only move within that parent. Ports and agent cards have independent, in-memory ordering. Workspace, terminal, and worktree order are saved across restarts.

## Announcing a new feature

When a new feature is something the user chooses (on or off, one look or another), add its step to the welcome tour in `crates/app/src/ui/onboarding.rs`:

1. Add the `Step`, its texts and its body, and its place in `Step::ALL`.
2. Return a new, unique key for it in `Step::feature`. Keys are saved in the user's preferences (`seen_features`): never rename or reuse one.

New users see it as part of the tour. Everyone else gets a **New in Telar** screen with only the steps they have not seen, once, on the next launch. Keep the setting in Settings too.

## Interface

- **Focus mode:** Settings → Focus mode, or the command palette, leaves only terminals and agents: no file viewer, Files tab, changed files or Open in Zed button. It only hides them; turning it off brings back the files and settings as they were.
- **Sizes:** drag the gap next to a sidebar, or the one between the terminals and the file viewer, to resize it; double-click restores the default. Sizes persist across restarts.
- **Crowded top bar:** when the workspace tabs do not fit, Commands shrinks to its icon, long names are cut, and past that the grouped selector stands in until there is room.
- **Top bar:** workspace picker with attention indicators and access to closed workspaces, new workspace, single/split layout, sidebar/inspector toggles, and a command menu. Single-pane mode hides other panes without stopping their terminal processes.
- **Left sidebar:** repository/worktree tree with the active branch highlighted, live ports, and clickable agent cards with real state, PID and subagent events. Clicking a worktree activates an existing terminal there or opens a new one.
- **Center:** compact terminal tabs with branch context, native live PTY panes, and a command composer. Enter sends the text directly to the active terminal's foreground program; this is not a separate AI chat. Drafts clear when switching terminals or workspaces.
- **Right inspector:** active terminal/agent details, hook source, session path, subagents and files reported by successful Claude edit/write hooks. File lists are deduplicated and bounded per session; they are not a Git diff, and unsupported agents show an honest empty state. “Open in Zed” opens the current directory; diff review is not implemented yet.
- **Floating surfaces:** dialogs, menus, popovers, tooltips and notices are built from `crates/app/src/ui/kit.rs`: one opaque tone, one radius, a hairline and no shadow. Each has at most one primary button (blue, or red when it stops or deletes something), and buttons show their own key.
- **Status bar:** workspace, branch, owned port/agent counts, active pane and terminal grid size. Sidebar and inspector visibility persist across restarts.

The screenshot-inspired shell keeps pure-black surfaces with subtle glass overlays. It does not replace real terminal output with sample agent conversations or invented activity.

For isolated runtime smoke checks, use a temporary `TELAR_DATA_DIR`, `TELAR_TEST_HIDDEN=1`, `TELAR_DEBUG_OPS="split,input:echo smoke-ok"`, and `TELAR_DUMP_AFTER=5000`. Hidden windows validate state/PTY behavior, not visual layout.

## Appearance and agent colors

Open **Telar → Settings…** (⌘,) or search for Settings in the command palette.
Themes apply immediately to the terminal and app UI without restarting shells.
**Telar Default** uses Ghostty-derived terminal colors on a solid background
(`#161820` without a Ghostty configuration); it never inherits Ghostty's
transparency, so choose **Window blur → Custom** for a translucent window.
**Current Ghostty** reads the effective Ghostty palette on
selection and startup, including configured colors and includes. Telar does
not write Ghostty configuration or import its keybindings. Choosing a theme
does not change the baseline font, padding, shell, or clipboard behavior.

Settings has three pages: **General**, **Notifications** and **Agents**.
Use Tab/Shift+Tab to move between its controls. While theme search is
focused, use ↑/↓ (or Page Up/Page Down) to highlight a result and Enter to
apply it. Enter/Space activate the focused row or button; Esc returns to the workspace.
**Window blur → Custom** lets you set **Window Opacity** (1–100%) and
**Window Blur Radius** (1–64) independently of the theme. The toolbar, sidebars,
terminal and app menus share the backdrop; the workspace and agent sidebars
use the same opacity as the terminal without an extra tint layer. Foreground
text stays opaque. At
100% window opacity, the background is solid and the saved blur radius has no
visible effect. Drag either slider, or use arrow keys and Home/End.
**Off** makes the window opaque; **Follow theme** uses the existing theme
behavior. On macOS, Telar falls back to system blur if the compositor rejects a
custom radius.

Rosé Pine, Tokyo Night and the bundled Warp palettes are available offline.
Telar discovers local palettes under `~/.warp/themes` once per launch. **Import Warp
theme** accepts a Warp `.yaml` or `.yml` palette from another location.
Telar stores a copy of an applied local or imported palette, so it continues to
work if the original file is moved. Background image references are ignored,
and gradients are converted to a single color.

**Agents** lets you set one identity color per registered type with a preset
or a custom `#RRGGBB` value. Reset restores the color from the agent registry.
Agent identity colors and status (such as attention) are independent.


## Agent metrics

Click an agent in the sidebar to see tokens, context, model, available provider
quotas, observed skills, and reported instruction files. Install or update the
agent hooks from **Agents → Install Hooks**, then start a new agent session.
For Claude, **Enable Usage Metrics** also provides context and reported quotas;
Telar does not replace an existing custom status line.

- **Observed · 24 h / 7 days** are rolling token totals available to this Telar
  installation, grouped by provider. They are not account-wide totals or billing
  figures. **Provider limits** are separate and show only windows reported by the
  agent. Codex's first cumulative sample establishes the local baseline if a
  session was already running.
- Claude context and estimated session cost come from its status line. Claude
  rules and skill invocations come from their corresponding hooks. On Claude
  and Codex, the hook reads a bounded tail of the local session log to project
  token metadata. Compatible OpenCode plugin versions report completed step
  tokens and observed skill calls. Unsupported fields show **Not reported**.
- Only usage metadata is recorded in the local `agent-usage.db`. The token
  ledger does not include prompts, log excerpts, or rule contents, and needs
  no network access. A bounded log tail and live events do not replace a
  complete historical usage report.

## How it works

- **Workspaces:** named groups of terminals, not folders. The sidebar groups terminals by repository → worktree using their current working directories. Terminals outside a repository appear under “Other folders”. The repository's + button creates a worktree at `<repo>.worktrees/<branch>`.
- **Persistence:** restarting restores open workspaces, terminal directories, names, and pane layouts—not running processes. Closing a workspace saves it for reopening under “Closed”; deleting removes it permanently.
- **Agent detection and resume:** foreground PTY process (`tcgetpgrp`) plus `crates/agents/src/agents.toml`. Add or override agents in `~/.config/telar/agents.toml`. An agent entry may set `resume = "<command> {session}"`; Telar replaces `{session}` with a shell-quoted session ID and sends the command only when the user clicks **Resume recent session**. Built-in templates are provided for Claude Code and Codex; other harnesses can configure their own command.
- **Agent state:** hooks (`telar-hook`) are the source of truth. Screen heuristics are used without hooks. Open **Install Hooks** in the Agents section or command palette to install or update one integration at a time. Telar asks for confirmation and backs up the selected configuration before writing. Review new Codex hooks using `/hooks` after restarting it. Claude usage is a separate opt-in using the official status line; Telar will not replace a custom status line. Other agents show usage as not reported.
- **Ports:** listening TCP ports are discovered in each terminal's process tree. A terminal serving a port moves to the “Ports” section.
- **Shell integration:** zsh, bash and fish (your login shell or Ghostty's `command`) load a small prompt hook so completions follow each terminal's real cwd, PATH, aliases, shell function names, and exit status, including shortcuts loaded by shell plugins. Fish also supports literal command-position abbreviations; accepting one inserts its expansion into the draft. Telar does not run plugin code itself or evaluate regex/function-backed abbreviations. The hook writes `sessions/<id>.state` with variable names only, never values. Turn it off with “Disable shell integration” in the command palette.
- **Command blocks:** the same hook wraps your prompt in an invisible link (`telar://prompt?seq=…&exit=…&ms=…&cwd=…`) that describes the command that just finished. Telar draws each prompt row as a block header instead: the command, then folder, duration and ✓ or the exit code. Your prompt and theme keep working; they are only hidden while Telar shows blocks. Duration needs zsh, fish or bash 5 (macOS ships bash 3.2, which shows no duration). Without shell integration the terminal shows the plain prompt.
- **Data:** `~/Library/Application Support/Telar/` contains `telar.db` (including command history), `telar.sock`, `shell/` (integration scripts), `sessions/` and `cache/` (Carapace). Override with `TELAR_DATA_DIR` for testing.

## Crates

`app` (UI) · `complete` (completion engine) · `config` (Ghostty appearance) · `term` (PTY + rendering + shell integration) · `sys` (processes/ports) · `agents` · `hooks` (including `telar-hook`) · `workspace` (SQLite + Git + history)

## Branding

`assets/banner.png` is the README banner. `assets/logo.svg` is the official user-supplied vector logo, preserved without changing its geometry. `assets/app-icon.svg` places the white mark on a pure-black rounded tile; `assets/logo.png` and `assets/Telar.icns` are deterministic icon exports. Run `scripts/generate-icon.sh` on macOS to regenerate them. Telar embeds the ICNS and applies it through AppKit at startup, so the Dock icon also works with `cargo run`. Finder/application-bundle icon metadata is a separate packaging concern. The banner was edited with the built-in image generator using the rendered logo as its identity reference; prompts are in `assets/PROMPTS.md`.

## Distributing the app

See the [macOS release guide](RELEASING.md) for DMG packaging, Homebrew casks,
and the Developer ID and notarization setup.

Every push to `main` runs `.github/workflows/build-macos.yml`: it builds ad-hoc
signed arm64 and x86_64 DMGs and updates the `nightly` prerelease in place (new
DMGs, then the tag, then the `nightly.json` manifest with `version`, `sha`,
`commit_time` and `url`), so the release never disappears. Publishing is never
cancelled halfway, and a run never replaces a newer nightly.

The app embeds its own commit through `crates/app/build.rs` (`TELAR_BUILD_SHA`
and `TELAR_BUILD_TIME` override git; invalid values are ignored with a build
warning). It fetches the manifest with the system `curl` five seconds after
launch and every six hours, or 15 minutes after a failed check, which is logged
to stderr. When the nightly commit is newer, a card offers **Download** (not
offered again until the next launch) and **Later** (skips that build). Builds
without git metadata skip the check. `TELAR_UPDATE_MANIFEST_URL` points the check
at another manifest (for example a `file://` path while testing), and
`TELAR_NO_UPDATE_CHECK=1` (or `true`, `yes`, `on`) disables it.

## Validation and safety

Run `scripts/check.sh` for formatting, all-target checks, strict Clippy, unit/integration tests and doctests with the locked dependency graph. For an isolated macOS runtime check:

```sh
cargo build --workspace --bins --locked
python3 scripts/smoke.py
```

The smoke test uses a disposable database and hidden windows, executes a harmless composer command in a real PTY, splits panes, closes/reopens a workspace, restarts, and checks SQLite integrity and socket cleanup. It does not validate visual layout, live agent integrations, frame latency or throughput.

The runtime is built separately with `--bins` so GPUI's dev-only test support is not unified into the smoke binary. Input tests use GPUI's deterministic test platform, but runtime smoke uses the real application/PTY path.

Hook transport accepts one newline-delimited JSON message (at most 256 KiB) per connection and uses a bounded ordered queue. The app acquires an exclusive instance lock **before** database access, restricts the socket to `0600`, safely recovers owned refused stale sockets and joins its worker at shutdown. Live listeners, ordinary files and symlinks are never unlinked. Each spawned PTY gets a fresh capability in `TELAR_HOOK_TOKEN`; hooks without the matching capability are ignored. Tokens are not persisted or logged. Existing opencode integrations need the user-confirmed hook installer to upgrade their owned plugin with a backup. Hook stdin/connect/write stages have 300 ms limits; oversized/time-out messages fail silently.

Git uses deadline-bound, cancellable subprocesses with bounded capture. Native notifications run on a bounded worker and all browser/editor/notification children are reaped. Terminal control events use bounded nonblocking delivery: redraw/title/bell coalesce, exit has reserved delivery, and excess protocol requests are counted/rejected rather than buffered indefinitely. Terminal output itself remains in the emulator grid.

The input supports cursor/selection editing, Unicode grapheme deletion and range-based IME composition. Repository cache and subagent history are bounded to current sessions. Store writes report errors before changing durable UI state; directory writes retry after failure. See [architecture](ARCHITECTURE.md) for ownership and budgets.

Terminal-originated OSC 52 clipboard **reads** are denied; explicit user paste still works. Terminal-originated clipboard writes remain supported. Persisted terminal/workspace IDs are migrated transactionally to non-reusing IDs; this keeps late events from addressing newly created sessions. See [the code review](CODE_REVIEW.md) for findings and remaining validation gaps.

The 17 local `.claude/skills` links point to the user's `~/.codex/skills` installation. They must be recreated when cloning on another machine; skill contents are not vendored in this repository.
