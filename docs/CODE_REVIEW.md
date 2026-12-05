# Rust / GPUI code review — 2026-12-03

## Findings and corrections

Findings refer to the original working tree (base `067862d` plus the pending black-glass UI/branding changes). Locations below identify the corrected code. P1 means security or wrong-resource/data-loss risk; P2 means functional correctness or bounded-resource robustness.

| Severity | Location | Failing condition and impact | Correction / evidence |
|---|---|---|---|
| P1 | `crates/term/src/view.rs`, `handle_events`, `ClipboardLoad` | Any program emitting a clipboard query could read the system clipboard without a user paste, including remote programs. | Reply with empty data. Explicit user paste is unchanged; terminal clipboard writes remain supported. This boundary was inspected, not tested against a live remote attacker. |
| P1 | `crates/hooks/src/server.rs`, `serve` / `HookServer::drop` | Startup unconditionally removed the socket path, disconnecting an existing listener or deleting a regular file. The listener thread also lacked an owned shutdown/join lifecycle. | Exclusive bind, `0600`, owned worker, cancellation, join and inode-checked cleanup. Tests cover existing listeners/files, replacement-file preservation and shutdown. |
| P1 | `crates/hooks/src/install.rs`, `quote` | Double-quoted hook paths still expanded shell substitutions, so a literal path containing `$()` or backticks could execute the wrong command. | POSIX single-quote escaping, tested through `/bin/sh` with apostrophes, quotes, spaces and substitutions. Non-NotFound config read errors now abort without overwriting configuration. |
| P1 | `crates/workspace/src/store.rs`, `migrate_stable_ids` | SQLite `INTEGER PRIMARY KEY` reused deleted maximum IDs. Queued hooks and async workspace completions could then address newly created sessions. | Transactional AUTOINCREMENT migration preserving IDs, closed state, layouts, terminal records and cascading foreign keys. Tests cover reopening, non-reuse, v1 migration, failure rollback and FK restoration. |
| P1 | `crates/app/src/app.rs`, `close_workspace` / `do_close_workspace` | A native confirmation captured a mutable vector index. Closing another workspace before confirmation could delete/close the wrong one. UI state was removed even if the DB write failed. | Capture persistent ID, resolve it at completion and persist before removing the live workspace. Preserve the active workspace when removing an earlier entry. |
| P2 | `crates/hooks/src/server.rs`, `read_message` / `run` | Unlimited reads and an unbounded channel permitted arbitrary memory growth; EOF-only framing stalled even after a complete message arrived. | 256 KiB frames, a bounded ordered queue with backpressure, newline framing, total read deadline and cancellation checks. Socket tests exercise oversized-message recovery, framing and shutdown. |
| P2 | `crates/app/src/workspace_state.rs` | Closing a pane to the left changed the focused terminal. Persisted duplicate/oversized layouts could render the same entity repeatedly or exceed the three-pane limit. | Extracted pure layout model with tests for focus preservation, hidden-terminal replacement, deduplication, invalid IDs and pane bounds. |
| P2 | `crates/app/src/app.rs`, composer subscription / `spawn_terminal` / `save_layouts` | A stale composer target could send a draft to a different process; failed PTY startup left a new saved terminal; failed layout writes were cached as successful. | Recheck target at submission, clear draft and IME together, roll back newly inserted failed terminals, cache layouts only after successful persistence. Runtime smoke verifies successful composer delivery and cleared drafts. |
| P2 | `crates/app/src/app.rs`, `submit_modal` / `remove_worktree` | Synchronous Git worktree operations blocked the foreground executor; introducing async completion without target identity could open a terminal in the wrong workspace. | Execute Git on the background executor and bind creation completion to the originating workspace ID. No latency or throughput improvement is claimed without measurements. |
| P2 | `crates/workspace/src/git.rs`, `add_worktree` / `worktrees` | Branch input was used as a filesystem component before validation; line-based porcelain parsing misread quoted/newline/non-UTF8 worktree paths. | Validate Git branch names before deriving paths; parse NUL-delimited byte paths. Tests cover invalid names, raw paths and real Git worktree operations. |
| P2 | `crates/sys/src/lib.rs`, `kill` / `parse_procargs2` / `cwd` | Casting arbitrary unsigned PIDs to signed values could target process groups. Invalid argument counts could request enormous allocations; unbounded C-string conversion depended on kernel termination. | Reject group/reserved/unrepresentable PIDs, validate counts, bound C-string parsing to the returned array and document unsafe proof sites. Tests cover invalid PIDs/counts and actual macOS process/port discovery. |
| P2 | `crates/term/src/backend.rs`, PTY duplication | Plain `dup` left the duplicate master inheritable by subsequently spawned shells. | Use an owned close-on-exec duplicate, removing manual raw-FD ownership conversion. Real PTY startup/shutdown is covered by runtime smoke. |
| P2 | `crates/term/src/view.rs` / `colors.rs` | Rendering discarded combining codepoints; color queries truncated named indices above 255; draining an endlessly refilled queue could monopolize a foreground update. | Preserve combining characters without allocating strings for ordinary cells, retain full palette indices, cap event batches and yield. Regression tests verify text, indexed colors and ordered/no-loss batch bounds. |
| P2 | `crates/config/src/lib.rs` / `crates/app/src/input.rs` | Nonfinite/invalid dimensions reached layout; IME/text insertion could introduce control characters into the single-line composer. | Validate finite geometry and sanitize single-line insertion paths, with regression tests. |
| P2 | `crates/agents/src/state.rs`, `on_hook` | Unknown or different-agent hooks marked a tracker authoritative, disabling its screen fallback or mutating the wrong agent's state. Completed subagent entries also accumulated indefinitely. | Validate source/event before mutation and prune expired completed entries. Tests verify foreign/unknown hooks leave tracker identity, state and fallback unchanged. |

## Architecture decisions

- Keep the existing seven-crate dependency boundaries. No new runtime, dependency, speculative cache, unsafe optimization or crate split was needed.
- Separate hook transport lifecycle into `hooks::server` with an owned guard, and pure pane invariants into `app::workspace_state`; the GPUI root coordinates them.
- Preserve native GPUI event subscriptions, the real PTY backend, pure-black/glass appearance, English UI, minimal README and the existing pending branding/UI work.
- Load the 17 installed skills, but ground APIs in this lockfile's `gpui 0.2.2` and local Rust, not examples from current Zed main. The missing `xctrace-rust-profile` skill was not fabricated or installed.

## Validation

Host: macOS / `aarch64-apple-darwin`, Rust `1.100.1`, Cargo `1.100.1`, Edition 2024. No project MSRV was declared or newly promised.

Baseline: 27 tests passed; formatting and strict Clippy failed. Final: 50 tests passed (23 added), format/check/strict Clippy and doctests passed, workspace/all-target build passed, and the isolated runtime smoke passed. Final validation commands:

```sh
scripts/check.sh
cargo build --workspace --all-targets --locked
python3 scripts/smoke.py
```

The check script covers format, all-target/all-feature compilation, strict Clippy, workspace tests and doctests. The smoke test uses disposable data and real PTYs to verify composer output, draft clearing, splitting, workspace close/reopen, restart record parity, socket cleanup and SQLite integrity/FKs. It has a 30-second timeout per app invocation. No user database or agent configuration is modified by the tests.

## Follow-up hardening and architecture (after `edaa5d2`)

The original remaining-work list above is historical. This follow-up resolves the verified runtime/design gaps rather than claiming that every possible application or upstream bug is eliminated.

| Problem | Implemented correction and evidence |
|---|---|
| Unbounded Alacritty event channel | Nonblocking bounded bridge with 128 protocol slots and 16 KiB string payload limits; coalesced redraw/latest title/bell and reserved exit delivery. Overload is counted and shown globally. Flood/concurrent-producer/closure tests verify bounds. The emulator grid retains PTY output; excessive control/protocol requests are explicitly rejected, not buffered forever. |
| Git subprocess hangs and cancellation | Shared `sys::command` boundary with nonblocking stdout/stderr, 1 MiB per-pipe budgets, per-command 30-second Git deadlines, cancellation and owned child cleanup. App/window drop and quit cancel the Git client. Tests cover both pipes, exit status, flood, timeout, cancellation and refusing cancelled Git mutations. |
| Zombie or stuck external helpers | Native notifications use a bounded actor with owned cancellation/join and two-second subprocess deadlines. Browser/Zed launches are reaped with five-second deadlines. Notifications pass strings as AppleScript arguments instead of interpolating source. |
| Stale sockets / concurrent instances | Acquire a user-owned, no-follow exclusive instance lock before DB open/migration. Recover only an owned socket whose connection is refused; never replace an active listener, symlink or ordinary file. Cleanup checks inode identity. Startup errors return before constructing GPUI instead of panicking or pretending persisted data is empty. Tests and smoke cover exclusive startup, failed startup and stale recovery. |
| Spoofed or previous-generation hook messages | Fresh 256-bit per-PTY capability, inherited only through its child environment. Binary and opencode plugin carry it; receiver rejects missing/mismatched capabilities. Tokens are neither persisted nor included in Debug. Actual executable/wire integration test verifies the protocol. Opencode's older owned plugin can be upgraded with backup after user confirmation. |
| Hook client stalls | Bound stdin read, socket connect and write stages to 300 ms each. The Node plugin also has a connection timeout. Missing/invalid/oversized payloads fail silently without disturbing agents. |
| Oversized stateful root/UI modules | Separate root orchestration into background, repositories, workspaces, terminals and operations. Separate presentation into chrome, inspector, workspaces, tree, ports, sidebar, panes and overlays. Keep pure layout/input rules outside GPUI ownership and prepare fallible startup I/O separately. See [architecture](ARCHITECTURE.md). |
| Input selection / IME corruption | Pure grapheme-aware editor with bounded UTF-8 storage and explicit UTF-16 conversion, marked-range replacement, relative composition selection, cursor/selection editing, copy/cut/paste and horizontal scrolling. A native GPUI input test exercises range handlers and keyboard editing over four scheduler seeds, alongside Unicode/model tests. |
| Persisted UI diverges on failure | Rename/close/preferences commit before applying in-memory changes. Failed terminal reads do not create replacement sessions. Live cwd is separate from last persisted cwd so failed writes retry. All banners remain visible with the sidebar hidden. SQLite busy contention fails after 50 ms for reporting/retry, not a multi-second UI wait. This is not a filesystem I/O deadline. |
| Path corruption | Git filesystem arguments/output retain OS bytes and do not strip legitimate trailing whitespace. SQLite keeps valid UTF-8 paths as legacy-compatible TEXT and only non-UTF8 paths as BLOB; both forms are read losslessly. Tests cover byte paths, legacy values and real Git worktrees under Unicode/newline/space paths. |
| Historical cache/subagent growth | Repository cache is pruned to live terminal directories and stale async results are discarded. Subagent tracking is capped at 256 with explicit omitted counts; unknown stops never finish unrelated agents. |
| Stale port stop / sensitive argv | Port actions carry the kernel process birth timestamp and revalidate identity/listening port before signalling. Failed stops remain visible instead of optimistically hiding the port. Process labels omit arbitrary command arguments. Tests cover stale identity and secret argument omission. |
| Completion-only hooks freeze Codex status | Fresh explicit screen activity can start the next Codex turn after a completion-only hook; older output cannot override completion and quietness is not treated as a replacement completion event. Full lifecycle integrations remain hook-authoritative. |

### Follow-up validation

- `scripts/check.sh`: format, all-target/all-feature check, strict Clippy, **75 tests**, and doctests pass. The native GPUI test runs four internal seeds (one Rust test, not four separately counted tests).
- A separate `cargo build --workspace --bins --locked` produces the real runtime without GPUI `test-support`; Cargo artifact feature metadata is checked separately from the dev/test graph.
- `python3 scripts/smoke.py` verifies real PTY output flood/composer delivery, cleared draft, split, workspace close/reopen, restart record parity, exclusive-instance rejection, stale-socket recovery, ⌘-click close, cleanup and SQLite integrity/FKs using disposable data. No user DB or agent configuration is changed.
- No speculative crate split or new async runtime was introduced. New direct production dependencies (`socket2`, `unicode-segmentation`) were already in the dependency graph; native GPUI test support adds dev-only transitive dependencies.

### Remaining verification boundaries

- No exhaustive claim of zero bugs: live agent CLI integration, macOS IME/accessibility acceptance and visual acceptance still require their real environments. The hook executable/wire and GPUI input are tested, not every upstream CLI release or OS interaction.
- No Criterion, frame-time, throughput, RSS, Instruments or xctrace measurements were made; correctness/flood bounds are not performance numbers. Any future benchmark must exclude GPUI `test-support`.
- Miri/sanitizers were not run. Miri is not installed on the local stable toolchain, and real macOS FFI/GPUI needs platform verification.
- macOS birth/listener revalidation prevents stale prompt actions but cannot make the final PID-based signal syscall atomic with that check. Capabilities also cannot sandbox a compromised OS account or programs already authorized inside the same terminal.
- `block 0.1.6` and `proc-macro-error2 2.0.1` still emit upstream future-incompatibility warnings. No broad third-party upgrade or local dependency fork was presented as an application fix.
- The 17 `.claude/skills` links remain local-machine links as requested, not a portable vendored bundle.
