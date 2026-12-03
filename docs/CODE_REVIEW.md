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

## Remaining limits and follow-up work

- Hidden-window smoke is not visual acceptance, live Claude/Codex/opencode integration coverage or an IME/accessibility interaction suite. Pure state tests do not replace GPUI scheduler tests.
- No Criterion, frame-time, throughput, RSS, Instruments or xctrace measurements were made. Event batch assertions prove bounded foreground work per batch, not bounded terminal-channel memory; Alacritty's event channel remains unbounded. A sustained-output profile/benchmark is appropriate follow-up before redesigning event coalescing.
- Miri/sanitizers were not run; Miri is not installed on the local stable toolchain, and the real macOS FFI / GPUI rendering path requires platform tests.
- `block 0.1.6` and `proc-macro-error2 2.0.1` emit upstream future-incompatibility warnings. They were not broadly upgraded during this correctness review.
- Existing/stale sockets are deliberately not removed on startup. After a crash, verify that no instance is using the path before removing the stale socket; otherwise the app reports hooks disabled.
- Git commands run off-thread but do not yet have subprocess deadlines/cancellation. PID-based port termination still has an OS PID-reuse race; a native process identity/revalidation design is separate follow-up work.
- Terminal/workspace identity stability does not authenticate hook clients. The socket is user-private, but another process under the same account could still send spoofed messages.
- The minimal input widget still does not implement full cursor/selection-based editing. The single-line and draft-target fixes are not a claim of full IME conformance.
- The `.claude/skills` symlinks are intentionally local-machine links to the installed Codex skills, not a portable vendored skill bundle.
