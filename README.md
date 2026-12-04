![Telar — A terminal for your coding agents](assets/banner.png)

An AI-first terminal for macOS that brings coding agents, terminals, and Git worktrees together in persistent workspaces. Built with Rust and GPUI.

**In development.** An experimental project; features and the interface may change.

## Install with Homebrew

On macOS 15 or later, install the development build from source:

```sh
brew tap neux-ai-lab/telar https://github.com/neux-ai-lab/telar.git
brew install --HEAD neux-ai-lab/telar/telar
telar
```

The formula builds from `main` and installs the `telar` command, not a Finder app. Use `brew upgrade --fetch-HEAD neux-ai-lab/telar/telar` to get a newer development build.
