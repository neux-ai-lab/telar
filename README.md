![Telar — A terminal for your coding agents](assets/banner.png)

**Telar is a macOS terminal for people who work with coding agents.** Keep your
shell, Claude Code, Codex, OpenCode, and Git worktrees together without losing
track of which session is running or waiting for you.

Telar is still in development. Features and the interface may change.

## Install on macOS

### Homebrew

On macOS 15 or later, install the development build from source:

```sh
brew tap neux-ai-lab/telar https://github.com/neux-ai-lab/telar.git
brew install --HEAD neux-ai-lab/telar/telar
telar
```

If you don’t have Homebrew, follow the instructions at [brew.sh](https://brew.sh/).
The formula builds from `main` and installs the `telar` command, not a Finder app.
Use `brew upgrade --fetch-HEAD neux-ai-lab/telar/telar` to get a newer development build.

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
| **Agent activity** | Spot agents that are running, waiting for input, or finished. Open the inspector for token usage, context, and other details when the agent reports them. |
| **Command blocks** | Type in the composer and each command appears once above, as a block with its folder, how long it took and whether it failed. Full-screen programs such as `vim` look as usual. |
| **Command suggestions** | Get suggestions from your history and current project. Press **Tab** to see choices and **→** to fill in the selected suggestion without running it. |
| **Project ports** | See which local ports are open and which terminals belong to them. |
| **Appearance** | Use Settings to switch themes, adjust window blur and opacity, and choose a color for each agent type. |
| **Update notices** | Telar checks the `nightly` release built from `main` and suggests downloading a newer build. Choose **Later** to skip that build. Set `TELAR_NO_UPDATE_CHECK=1` to turn the check off; `0` keeps it on. |

## Good to know

- **⌘⇧P** opens the command palette, where you can search for actions.
- Telar can read your local Ghostty appearance settings without changing them.
- For more command and flag suggestions, you can optionally run
  `./scripts/fetch-carapace.sh release` from the Telar folder.
- Look through [open issues](https://github.com/neux-ai-lab/telar/issues) if you
  hit a problem. See [Development](docs/DEVELOPMENT.md) for advanced setup and
  contribution details.
- See the [roadmap](docs/ROADMAP.md) for what is planned next and why.
