# Plan: AI-first terminal for managing agents (Telar)

## Context
Kev wants a terminal of his own in the style of Warp, but focused on **managing coding agents** (Claude Code, Codex, opencode and others): see what is running in each terminal and what state it is in, group terminals into **workspaces** (a project, or a folder holding several projects) with **sub-workspaces per git worktree**, see sub-agent activity when sub-agents are launched, and integrate **Zed** by default. The directory `/Users/kev/neux-ai/terminal` was empty: the project starts from scratch.

### Decisions made
- Stack: **native Rust with GPUI** (Zed's UI framework).
- Platform: **macOS only** at first.
- Agent detection: **process tree + hooks** from each CLI.
- Workspace = a project or a folder that contains projects; it can have **sub-workspaces = git worktrees**; it shows sub-agents when they become active.
- Zed: open paths in Zed, link workspace ↔ Zed project, review agent diffs in Zed (phase 2).
- Own AI: agent orchestrator, per-terminal summary/status, explain errors/suggest a fix; **multi-provider** (phase 3).
- **MVP = terminal + workspaces + detection.**

## Architecture (Cargo workspace)
```
crates/
  app/          main binary: GPUI window, sidebar, tabs/splits, keymaps
  term/         emulation (alacritty_terminal crate) + PTY + GPUI rendering of the grid
  workspace/    Workspace → SubWorkspace (worktree) → Terminal model; persistence
  agents/       agent registry (TOML), process-based detection, state machine
  hooks/        unix socket server + `telar-hook` binary that the CLIs call
  ports/        scan of LISTEN ports per process tree (libproc) and their link to terminals
  zed_bridge/   (phase 2) wrapper around the `zed` CLI
  ai/           (phase 3) Anthropic/OpenAI/Ollama providers, orchestrator
```
License note: GPUI is Apache-2.0, but Zed's `terminal`/`terminal_view` are GPL-3. Use `alacritty_terminal` (Apache/MIT) directly and write our own renderer (copying from Zed would force a GPL license).

### Key pieces
1. **Terminal (`term`)**: `alacritty_terminal::Term` + its `tty` for the PTY; a reader thread that sends events to GPUI; a GPUI element that paints cells, cursor and selection with monospaced text. Splits and tabs live in `app`.
2. **Detection (`agents`)**:
   - Foreground process of the PTY: `tcgetpgrp(fd)` → pid → name and arguments via `libproc`/`sysinfo`. Polled every ~500 ms and whenever there is output.
   - Built-in `agents.toml`, extensible by the user: `{ id, binary_names, args_match, icon, hook_kind, idle_regex }` for claude, codex, opencode, gemini, aider…
   - States: `Idle | Running | WaitingInput | Done | Error`. Primary source: hooks; fallback: regex heuristic over the last lines plus inactivity.
3. **Hooks (`hooks`)**: each PTY gets `TELAR_TERM_ID` and `TELAR_SOCK`. The `telar-hook` binary reads the event JSON from stdin and forwards it to the socket.
   - Claude Code: install hooks (`SessionStart`, `UserPromptSubmit`, `PreToolUse`, `Stop`, `Notification`, `SubagentStop`) in `~/.claude/settings.json`, always with the user's confirmation.
   - Codex: `notify` in `~/.codex/config.toml`.
   - opencode: event plugin.
   - `SubagentStop` and task events make it possible to list **sub-agents** under their terminal in the sidebar.
4. **Workspaces (`workspace`)**: tree `Workspace { root, kind: Project|Folder, projects[], worktrees[], sub_workspaces[] }`.
   - A project workspace has its own worktrees.
   - In a folder workspace, each inner project (repo) shows its worktrees.
   - A sub-workspace can also be a worktree with its own terminals and agents.
   - Worktrees are discovered with `git worktree list --porcelain` and created or removed from the UI (`git worktree add/remove`).
5. **Ports and console (`ports`)**: per-workspace panel with the open ports.
   - Every ~2 s, walk each terminal's process tree (shell pid → descendants) and list its LISTEN sockets with `libproc` (`proc_pidfdinfo` / `PROC_PIDFDSOCKETINFO`). Fallback: `lsof -nP -iTCP -sTCP:LISTEN`.
   - Each port is shown as `:3000 · node (vite) · terminal "dev" · worktree feat-x`.
   - **Console**: one click takes you to the terminal that started the process. Since Telar owns that PTY, it can also open a dedicated read-only view of its output, filterable and searchable.
   - Ports from processes outside Telar: shown as "external", without a console, with pid and command.
   - Actions: open `http://localhost:PORT` in the browser, copy the URL, kill the process (with confirmation), restart the command.
   - Warning when an agent starts a new server or when two worktrees collide on the same port. State is stored in SQLite (`rusqlite`) in `~/Library/Application Support/Telar/`. The layout and each terminal's cwd are restored.
6. **UI (`app`)**: the left sidebar shows **only the active workspace**.
   - **Top**: switcher with all workspaces (compact list or tabs with icon, name and an indicator of active or waiting agents). Clicking one changes the sidebar contents.
   - **Body**: projects → worktrees → terminals of the active workspace, each terminal with the agent icon, a status dot and its sub-agents.
   - **"Ports" section**: only the LISTEN ports active right now (updated live).
     - If a terminal is serving a port, it **disappears from the terminal list** and shows up under "Ports" as a terminal entry: `:3000 · vite · ▸ terminal "dev"`. One click opens that terminal (its console).
     - When the port closes, the terminal goes back to the normal list.
     - Ports outside Telar are listed separately, without a console.
   - Central area with tabs/splits; status bar with the number of active agents and open ports. macOS notification when an agent moves to `WaitingInput` or `Done`.

## Phases
- **Phase 0 (setup)**: Cargo workspace, `gpui` dependency via git (pinned to a zed-industries/zed commit), empty window.
- **Phase 1 (MVP)**: working terminal (interactive shell, colors, scroll, copy/paste, resize), tabs and splits, workspaces (project or folder) with worktrees in the sidebar, agent and state detection via processes and hooks, open-ports panel with a jump to its console, persistence.
- **Phase 2 (Zed)**: clickable `file:line` paths → `zed path:line`; "Open workspace in Zed" button (`zed <root>`) that opens the right worktree; when an agent finishes, `git diff` of the changed files → `zed --diff`.
- **Phase 3 (AI)**: `ai` crate with a `Provider` trait (Anthropic with the latest Claude models, OpenAI, Ollama); per-terminal summary from the buffer; explain errors in one click; orchestrator that creates worktrees, launches sub-agents in new terminals and aggregates their state.

## Verification
- `cargo build && cargo run -p app` opens the window; run `zsh`, `vim` and `htop` to check rendering and resize.
- Launch `claude`, `codex` and `opencode` in separate terminals: the sidebar shows the right agent and the state changes (sending a prompt moves it to Running; finishing moves it to Done or WaitingInput).
- Create a worktree from the UI and check it with `git worktree list`; restart the app and verify the workspaces are restored.
- Run `npm run dev` (or `python -m http.server 8000`) in a worktree terminal: the port shows up in the panel with its terminal and worktree; that terminal disappears from the terminal list and appears under "Ports"; one click opens its console; "kill" closes it, the port disappears from the panel and the terminal returns to the list. Switching workspaces with the top switcher changes the whole sidebar. A `python -m http.server` started outside Telar shows up as external.
- Unit tests: `lsof` parser (fallback) and pid → terminal mapping; `agents.toml` parser, state machine, `git worktree --porcelain` parser.

## Name: **Telar**
- App name: **Telar** (Spanish for "loom": it weaves many threads, the agents, into a single piece). Binary `telar`, hook `telar-hook`, environment variables `TELAR_TERM_ID` and `TELAR_SOCK`. Data in `~/Library/Application Support/Telar/`.
- Crates and repo use the `telarterm` prefix (`telarterm-app`, `telarterm-term`…). The `telar` crate already exists on crates.io: it is an unrelated Rust UI framework.
- Check on 2026-12-03: there is no terminal or agent tool called Telar. github.com/telar, telar.dev and telar.app are taken. telar.sh has no DNS. `telarterm` is free on crates.io, GitHub, Homebrew and on .dev, .app and .sh. Before publishing, the domain still needs to be confirmed with a registrar and a trademark search done.
- Other candidates considered: Micelio/Mycel, Bandada, Nexo, Quórum, Faro, Colmena/Hivra, Kōan, Neuxterm/Neux, Forja.
