# Telar roadmap

**Status:** proposal, waiting for approval. Nothing here is scheduled yet.

**The bet:** Telar wins by saving the developer's attention, not by running
more agents. Every tool in this space can already run ten agents in ten
worktrees. What people report breaking is the human: approvals waiting
unnoticed, re-learning what each agent did, and reviewing work that collides.
Telar already sees every agent, every PTY and every file an agent touches, so
it can solve those problems where others only show a status dot.

## At a glance

| Phase | Theme | Items |
| --- | --- | --- |
| **1. Now** | Trust the basics | PR checks in CI · Resume agents on reopen · Signed nightly with in-app install |
| **2. Next** | Attention-first (the differentiator) | Triage inbox · Collision radar · Catch-up card · Verified done |
| **3. Later** | Keep up with the field | Task on a new worktree · Changes panel · Usage and cost view · Phone approvals |

Effort: **S** is a few days, **M** is one to two weeks, **L** is several weeks.

## What already exists

Research in December 2026 found a crowded field. The same features appear in
almost every tool, so they are table stakes, not reasons to switch.

| Tool | Form | Notable for |
| --- | --- | --- |
| [cmux](https://github.com/manaflow-ai/cmux) | Native macOS terminal (libghostty), open source | Closest to Telar: reads Ghostty config, hooks, panes glow when an agent needs input. Does not resume agents after relaunch. |
| [Superset](https://superset.sh/parallel-coding-agents) | Desktop app, open source | 10+ agents, one worktree each, built-in diff viewer, commit and merge. |
| [Conductor](https://madewithlove.com/blog/conductor-running-multiple-ai-coding-agents-in-parallel/) | Native macOS app | Worktree per agent with a review, merge and pull request flow. |
| [Claude Squad](https://www.augmentcode.com/tools/open-source-agent-orchestrators) | Terminal UI on tmux | Lightweight; review happens in the agent or the editor. |
| [Warp](https://warp.dev/agents) | Terminal and cloud platform | Agent management panel, cloud agents, shared rules and prompts. |

**Table stakes:** a worktree per agent, a status sidebar, notifications, split
panes, a diff viewer.

**Open problems that developers report** ([1](https://pub.towardsai.net/i-ran-4-claude-code-agents-in-parallel-the-bottleneck-was-me-f596bc7f393e),
[2](https://dev.to/stravukarl/what-actually-breaks-when-you-run-5-claude-code-agents-in-parallel-1lbd),
[3](https://simonwillison.net/2025/oct/5/parallel-coding-agents/)):

- Review, not generation, is the bottleneck: four agents finish in 25 minutes,
  review and merge take three hours.
- Agents wait unnoticed for an approval, in one report for 40 minutes.
- Switching back to an agent means re-learning what it was doing.
- Two agents edit the same file, and no tool flags it before review.
- An agent reports "done" while its tests never ran.

Phase 2 targets exactly these.

## Telar's starting advantages

- **Native and fast:** Rust and GPUI, with a composer that gives command
  suggestions from history and the project before anything reaches the shell.
- **Deep agent awareness:** hooks plus screen patterns for Claude Code, Codex
  and opencode, including the files each agent touched.
- **Shell integration:** Telar knows each command's directory and exit status.

## Phase 1 — Trust the basics

| Item | Problem today | Proposal | Effort |
| --- | --- | --- | --- |
| **PR checks in CI** | No workflow runs `scripts/check.sh` or the tests on pull requests. | Run `scripts/check.sh` on every pull request on a macOS runner. Pin Rust with `rust-toolchain.toml` so new lints never break the build unexpectedly. | S |
| **Resume agents on reopen** | Layouts restore, agents do not; every relaunch means starting them again. cmux has the same gap, so closing it is a visible win. | Remember the agent and session id per terminal (Telar already lists resumable Claude sessions) and offer **Resume**, for example `claude --resume <id>`. | M |
| **Signed nightly with in-app install** | The nightly DMG is ad-hoc signed, so macOS warns on first open, and the update card only opens a web page. | Sign and notarize the nightly like `release-macos.yml`, then let **Download** fetch, verify `SHA256SUMS` and replace the app after confirmation. | M |

## Phase 2 — Attention-first

Each item answers one of the open problems above, and each builds on data
Telar already collects.

| Item | Answers | Proposal | Effort |
| --- | --- | --- | --- |
| **Triage inbox** | Approvals waiting unnoticed | One keyboard-driven queue of every agent waiting for input, across workspaces, oldest first. Each entry shows the actual request (the command or file the agent wants to touch) and can be approved or denied in place, like triaging email. Needs a short spike: answer through the agent's hook where it supports one, otherwise send the choice to its PTY. | M |
| **Collision radar** | Agents editing the same file | Compare the touched files of all live agents and flag overlaps as they happen: "Claude in `auth-fix` and Codex in `login-ui` both changed `session.rs`". Warns before review instead of at merge time. | S |
| **Catch-up card** | Re-learning what an agent did | When you jump to an agent, show what happened since you last looked: how long it waited, files touched, commands run and their exit status. Built from events Telar already records; no model call needed. | S |
| **Verified done** | "Done" without tests | When an agent stops, optionally run the project's check command (for example `cargo test`) in its directory and mark it **done and verified** or **done, checks failing**. The inbox sorts verified work first. | M |

## Phase 3 — Keep up with the field

Expected by users who compare tools, but not where Telar stands out.

| Item | Proposal | Effort |
| --- | --- | --- |
| **Task on a new worktree** | Name a task; Telar creates the branch and worktree, opens a terminal and starts the agent. Offer cleanup when done. | M |
| **Changes panel** | The touched files of an agent with their diff, and a click to open each in the editor. | M |
| **Usage and cost view** | Tokens and cost per session, workspace and day, from the usage Telar already records. | M |
| **Phone approvals** | Push waiting requests to the phone. Several third-party hooks already do this, so integrate with one rather than build a mobile app. | S |

## Out of scope for now

- **Linux and Windows.** Telar depends on macOS process inspection and
  packaging. Revisit after Phase 2.
- **Cloud agents.** Telar stays a local terminal; Warp and others cover the cloud.
- **A built-in editor.** The changes panel links out to the user's editor.

## How to approve

Reply on the pull request with one of:

- **Approve as is.** Each Phase 1 item becomes an issue and work starts in order.
- **Approve with changes.** Name the items to move, add or drop.

Every approved item becomes its own issue and pull request, small enough to
review in one sitting.
