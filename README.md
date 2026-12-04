![Telar — A terminal for your coding agents](assets/banner.png)

**Telar is a macOS terminal for people who work with coding agents.** Keep your
shell, Claude Code, Codex, OpenCode, and Git worktrees together without losing
track of which session is running or waiting for you.

Telar is still in development. Features and the interface may change.

## Install on macOS

### Download the Mac app (.dmg)

Open [Telar Releases](https://github.com/neux-ai-lab/telar/releases) and download
the `.dmg` listed under **Assets** once it's published. Open the download, drag
**Telar** into **Applications**, then open it from there.

### Homebrew

Once the cask is published, open Terminal and run:

```sh
brew install --cask null-ai-lab/tap/telar
```

If you don’t have Homebrew, follow the instructions at [brew.sh](https://brew.sh/)
or use the Mac download above. If the release hasn’t been published yet, you can
still build Telar using the steps below.

### Build it yourself (optional)

You’ll need a Mac, access to this repository, and two free tools:

1. Open **Terminal** (the app that comes with your Mac). If you haven't installed
   Apple's command-line tools, paste the following and follow the prompt:

   ```sh
   xcode-select --install
   ```

2. Install Rust using the instructions at [rustup.rs](https://rustup.rs/).
   After installing, open a fresh Terminal window.
3. Copy and paste these lines to download, build, and open Telar. The first run
   may take a few minutes.

   ```sh
   git clone https://github.com/neux-ai-lab/telar.git
   cd telar
   cargo build --workspace --bins --release --locked
   ./target/release/telar
   ```

To open it again, return to the `telar` folder and run
`./target/release/telar`. Telar doesn't install coding agents for you; install
the agent you want and sign in using its own instructions first.

## Your first workspace

1. Press **⌘O** and choose a project folder.
2. Press **⌘T** to open another terminal, or **⌘D** to split the current one.
3. Start your agent just as you would in Terminal, for example with `claude`,
   `codex`, or `opencode`.
4. Click an agent in the sidebar to jump to its terminal. For more detailed
   activity, choose **Install Hooks** from the Agents section. Telar asks before
   modifying an agent's settings.

## What you can do

| Feature | How it helps |
| --- | --- |
| **Workspaces** | Keep each project’s terminals together. Telar restores your saved workspace layout when you reopen it, but does not resume running processes. |
| **Split terminals** | Keep your agent, shell, and dev server visible at the same time. |
| **Git worktrees** | See which checkout a terminal belongs to and switch between branches without mixing their sessions. |
| **Agent activity** | Spot agents that are running, waiting for input, or finished. Available details vary by agent and by whether its hooks are enabled. |
| **Command suggestions** | Get suggestions from your command history and current project. Try **Tab** when typing a command or file path. |
| **Project ports** | See which local ports are open and which terminals belong to them. |

## In preview

The [Settings preview](https://github.com/neux-ai-lab/telar/pull/4) adds live
themes, adjustable window blur and opacity, and custom colors for agents.
The console uses colors to distinguish commands, flags, and paths: **Tab**
opens suggestions and **→** fills in the selected suggestion without running it.
The agent inspector also shows token and context details as each agent reports
them. These features depend on the version you install.

## Good to know

- **⌘⇧P** opens the command palette, where you can search for actions.
- Telar can read your local Ghostty appearance settings without changing them.
- For more command and flag suggestions, you can optionally run
  `./scripts/fetch-carapace.sh release` from the Telar folder.
- Look through [open issues](https://github.com/neux-ai-lab/telar/issues) if you
  hit a problem. See [Development](docs/DEVELOPMENT.md) for advanced setup and
  contribution details.
