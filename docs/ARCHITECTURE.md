# Telar architecture

Telar is a nine-package, macOS-native application. Keep package boundaries for dependency/lifecycle isolation; use modules, not more crates, for cohesive UI concerns.

```text
app (GPUI orchestration + presentation)
 ├─ complete ── sys           completion engine (no UI): parsing, providers, ranking, history, Carapace sidecar
 ├─ term ── config             real PTY, emulator, bounded event bridge, rendering, shell integration
 ├─ workspace ── sys           SQLite persistence, cancellable Git commands
 ├─ agents ── sys              registry and per-terminal agent state machine
 ├─ syntax                    tree-sitter highlight spans for the file viewer (no UI)
 ├─ hooks                     private capability-bearing Unix transport + installer
 └─ config / sys              appearance and native process inspection
```

## Ownership and lifecycle

| Owner | Resources / contract |
|---|---|
| `Startup` | Exclusive instance lock/socket before DB open; validates saved records and propagates failure before GPUI construction. Transfers resources to the root. |
| `Telar` | Workspaces, terminal entities, persisted preferences, background tasks and Git cancellation. Quit saves layouts, cancels Git and drops owned workers; entity drop also cancels resources. |
| `app::{background,repositories,workspaces,terminals,operations}` | Coordinate effects and commit successful persistence before applying durable state. Async completions use stable IDs, never stale vector indexes. |
| `workspace_state` / `input::model` | Pure pane invariants and Unicode/IME editing rules, independently regression-tested. |
| `ui::*` | Native presentation from live state. No simulated agent activity. Global errors stay visible even when the sidebar is hidden. External launches hand off to bounded subprocess execution. |
| `HookServer` | Owns worker, private socket inode and advisory lock. Cancels/joins before unlinking only its own socket. Lock file stays linked to prevent split-lock races. |
| PTY backend / event bridge | Alacritty owns emulator output. Listener callbacks never wait for UI capacity while holding the grid lock; redraw/title/bell coalesce, lifecycle exit is reserved, excess control requests are explicitly counted. |
| `syntax::highlights` | Pure and thread-local. One tree-sitter parser and compiled highlight query per language, loaded on first use; a grammar or query that fails to load leaves text unpainted instead of failing the read. Spans come back sorted and non-overlapping, narrowest-first where captures overlap. Markdown has two grammars and nested constructs, so it walks its trees instead (`markdown.rs`) and paints code fences as the language they name. The app calls it once per file on the background executor, never per frame. |
| `app::files` | Changes of every working copy listed in the sidebar and the tree of the focused terminal's one. One background scan at a time, every ten seconds, only for what is on screen, with `--no-optional-locks` so it never blocks an agent's commit. Rows are built when a scan lands, never per frame. The viewer beside the terminals is read-only (its text can be selected and copied) and re-reads its file when its line counts change. |
| `complete::Engine` | Pure and thread-safe. Parses once per keystroke, runs `Instant` providers inline and hands `Async` providers (files, Carapace, agent sessions) to the app, which runs them on the background executor. Every edit is a new generation: the previous `Cancellation` is cancelled (killing a running Carapace child) and stale results are dropped. |
| `app::completion` | Composer glue: per-terminal `ShellContext`, ghost text/highlight decorations, the Tab menu, ↑/↓ history browsing and history persistence. Cleared when the target terminal changes or a program takes over the PTY. |
| Shell integration (`term::shell_integration`) | zsh (`ZDOTDIR`), bash (`--init-file`, emulating login startup) and fish (`--init-command`) get a prompt hook that rewrites `<data>/sessions/<id>.state` (0600 in a 0700 dir) with builtins only: shell, cwd, PATH, aliases, exported variable **names** and last exit status. Never values or the hook capability. Applies to the login shell or a configured zsh/bash/fish `command`; other programs run untouched. Opt out via the palette (`shell_integration=false`). State files are removed when terminals close and pruned at startup. The hook also wraps the prompt in an OSC 8 link, `telar://prompt`, with the previous command's exit status, duration and cwd (right prompts get `telar://rprompt`). |
| Command blocks (`term::blocks`) | Pure row classification over the alacritty grid: rows with a `telar://prompt` link become block headers (or empty rows for extra prompt lines), and a block's result comes from the next prompt down. Links live in cells, so blocks follow scroll, scrollback eviction and reflow without tracking line numbers. The view replaces rows in place (one to one with PTY rows) and skips the alternate screen. |
| Notification service | One worker, bounded admission, cancellation and join. The packaged app posts native UserNotifications credited to Telar; clicks return through the delegate as `telar://focus` URLs. Unbundled builds fall back to terminal-notifier or `osascript`, never leaving unreaped processes or interpolating body text as AppleScript source. |
| `attention` | Pure notification policy: global kinds and quiet mode, per-workspace overrides (`ws_notify:<id>`, quieter only), deduplication per terminal, agent session and state (hook reports re-arm at once, screen-fallback repeats within ten seconds are dropped) and click targets. The packaged app declares the `telar` URL scheme; a click opens `telar://focus?terminal=<id>&workspace=<id>`, which can only bring a terminal, its workspace or the window forward. Development builds keep posting as Telar without a click target. |

## Runtime budgets

- Hook frame: 256 KiB; ordered channel: 64 slots plus the producer reservation provided by `futures::mpsc`; total connection read deadline: two seconds, interruptible on shutdown.
- Hook client: 300 ms each for stdin, socket connect and write. Opencode socket timeout: 300 ms.
- Terminal event bridge: 128 queued protocol events; string payloads/latest title: 16 KiB; redraw/bell/lifecycle slots are coalesced/reserved. No producer-side blocking on UI capacity. Rejected control events are observable, not silently called lossless.
- Input text: 64 KiB; selection and marked ranges are UTF-8 byte boundaries internally, converted explicitly at the UTF-16 platform boundary.
- Subagents: 256 tracked entries; additional observations are reported as omitted. Touched-file history remains capped at 128.
- Repository cache: only live terminal directories and their repositories; stale async results do not resurrect historical directories.
- Subprocess output: one MiB per stdout/stderr pipe. Git: 30 seconds **per command**, cancellation shared across the root's client clones. Browser/editor: five seconds; notification delivery: two seconds with a 16-message queue. Failures/cancellation kill and reap owned children; a reaped PID is never signalled by cleanup.
- SQLite busy contention: 50 ms before error/report/retry. This does not promise a deadline for underlying disk I/O.
- Completion: instant providers ≤ 2 ms per keystroke (measured ~0.1–0.3 ms release after the first PATH scan, which runs async once per PATH/mtime change). Carapace: 1.5 s deadline (cold start), ~40 ms warm, 1 MiB output, env limited to PATH/HOME/locale; 256-entry, 10 s LRU. Directory listing: 2 000 entries. Ghost-only async work waits for a 90 ms pause; an open menu runs it immediately. Suggestions capped at 200.
- History: 10 000 rows indexed in memory at startup, 50 000 rows on disk (pruned on insert). Commands starting with a space are not recorded.

## Identity, persistence and trust

Workspace/terminal IDs are non-reusing SQLite identities. A new PTY generation gets a new random capability even when reopening the same persisted terminal ID. Capability holders inside a terminal are authorized to report its agent events; this is not an OS-account sandbox.

Kernel process birth timestamps accompany port-stop prompts. Revalidation rejects stale processes/ports; the final macOS PID-based signal still has a small check/syscall race, so no atomic process-handle guarantee is claimed.

Live cwd is distinct from the last successfully persisted cwd. Read errors are not empty sessions; failed writes do not optimistically rename/close durable resources. UTF-8 paths remain SQLite TEXT for compatibility; non-UTF8 paths use lossless BLOB storage, and both legacy/new representations are readable. Layout and stable-ID migrations preserve records and foreign keys transactionally.

Never log hook capabilities or arbitrary process arguments. Terminal-originated clipboard reads remain denied; explicit user paste is allowed. Appearance stays pure black/glass with English UI and Ghostty's imported fonts/accents.

## Verification

`scripts/check.sh` covers format, compile, strict Clippy, unit/integration tests and doctests. Native input tests use GPUI's deterministic scheduler. Build the runtime separately with `cargo build --workspace --bins --locked` before `python3 scripts/smoke.py`; runtime artifacts must not enable dev-only GPUI test support.

The smoke check uses disposable data and real PTYs, including sustained output, restart and competing-instance checks. It is not visual acceptance or a frame-rate/throughput benchmark. See [code review](CODE_REVIEW.md) for evidence and residual validation boundaries.
