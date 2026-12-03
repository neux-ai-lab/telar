//! The provider contract. A provider turns a parsed request into one batch of
//! candidates for a single replace range; the engine ranks, merges and dedups.
use crate::context::ShellContext;
use crate::parse::LineInfo;
use std::ops::Range;
use std::sync::Arc;

pub use telarterm_sys::command::Cancellation;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Command,
    Subcommand,
    Flag,
    Argument,
    File,
    Directory,
    Alias,
    Variable,
    History,
    Agent,
    Branch,
    Script,
    Host,
    Process,
    /// Build/run target (cargo binaries, examples, profiles).
    Target,
}

impl Kind {
    /// Default menu section for candidates that don't name one.
    pub fn group(self) -> &'static str {
        match self {
            Kind::Command => "Commands",
            Kind::Subcommand => "Subcommands",
            Kind::Flag => "Options",
            Kind::Argument => "Arguments",
            Kind::File | Kind::Directory => "Files",
            Kind::Alias => "Aliases",
            Kind::Variable => "Variables",
            Kind::History => "History",
            Kind::Agent => "Agents",
            Kind::Branch => "Branches",
            Kind::Script => "Scripts",
            Kind::Host => "Hosts",
            Kind::Process => "Processes",
            Kind::Target => "Targets",
        }
    }
}

/// Something the app does for a candidate besides inserting text.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    /// Replace the whole line and run it in this terminal.
    Run(String),
    /// Run a line in a new terminal opened in the same directory.
    RunInNewTerminal(String),
    /// Open (or create) a worktree for `branch` and a terminal in it.
    OpenWorktree {
        repo: std::path::PathBuf,
        branch: String,
    },
    OpenInZed(std::path::PathBuf),
    /// Show the Telar terminal with this id.
    FocusTerminal(i64),
    /// Switch the composer to AI mode with this prompt.
    AskAi(String),
}

/// Secondary action (⌥↵) with its label.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AltAction {
    pub label: String,
    pub action: Action,
}

impl AltAction {
    pub fn new(label: impl Into<String>, action: Action) -> Self {
        Self {
            label: label.into(),
            action,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tone {
    #[default]
    Neutral,
    Good,
    Warn,
    Accent,
}

/// A value that is costly to compute and only shown in the detail panel.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Lazy {
    /// `git diff --shortstat base...branch` in `repo`.
    GitDiff {
        repo: std::path::PathBuf,
        base: String,
        branch: String,
    },
}

/// Content of the detail panel for one candidate.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Detail {
    pub title: String,
    pub badges: Vec<(String, Tone)>,
    /// (label, value); a field without label continues the previous one.
    pub fields: Vec<(Option<String>, String)>,
    /// Field computed when the panel opens: (label, how).
    pub lazy: Option<(String, Lazy)>,
    /// Label of ↵ ("Checkout here").
    pub primary: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Latency {
    /// In-memory work under ~1 ms: runs inline on the keystroke.
    Instant,
    /// I/O or subprocesses: runs on a background thread, cancellable.
    Async,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    /// Shell source that replaces the batch's range.
    pub replacement: String,
    /// What the menu shows and what fuzzy matching runs against.
    pub display: String,
    pub description: Option<String>,
    pub kind: Kind,
    /// Insert a space after accepting (false for directories, `--flag=`, `$VAR}`…).
    pub append_space: bool,
    /// Provider-specific bias (history frequency, ignored files…).
    pub boost: i32,
    /// Text matched against the needle when it differs from `display`.
    pub filter: Option<String>,
    /// Menu section ("Local branches"); `None` uses the kind's default.
    pub group: Option<String>,
    /// Small badge after the text ("worktree").
    pub tag: Option<String>,
    /// ↵ runs the line after inserting (checkout, `cd`, scripts…) instead of
    /// only completing the token.
    pub run: bool,
    pub alt: Option<AltAction>,
    pub detail: Option<Arc<Detail>>,
}

impl Candidate {
    pub fn new(value: impl Into<String>, kind: Kind) -> Self {
        let value = value.into();
        Self {
            display: value.clone(),
            replacement: value,
            description: None,
            kind,
            append_space: true,
            boost: 0,
            filter: None,
            group: None,
            tag: None,
            run: false,
            alt: None,
            detail: None,
        }
    }
    pub fn group(mut self, group: impl Into<String>) -> Self {
        self.group = Some(group.into());
        self
    }
    pub fn describe(mut self, description: impl Into<String>) -> Self {
        let description = description.into();
        self.description = (!description.is_empty()).then_some(description);
        self
    }
}

/// One provider's answer for one replace range.
#[derive(Clone, Debug)]
pub struct Batch {
    pub source: &'static str,
    /// Text the candidates' `display` is fuzzy-matched against (may differ from the
    /// token: a path's basename, a variable's name).
    pub needle: String,
    pub replace: Range<usize>,
    pub items: Vec<Candidate>,
    /// Provider priority added to every score.
    pub weight: i32,
}

#[derive(Debug)]
pub struct Request {
    pub line: String,
    pub cursor: usize,
    pub ctx: Arc<ShellContext>,
    pub info: LineInfo,
    /// The cursor word with aliases expanded: what external completers should see.
    pub expanded: Option<Expanded>,
    pub generation: u64,
}

/// Command words after alias expansion (`gco ma` with `gco='git checkout'`
/// → `["git", "checkout"]`, current `ma`).
#[derive(Clone, Debug)]
pub struct Expanded {
    pub words: Vec<String>,
}

impl Request {
    /// Command name after alias expansion.
    pub fn command(&self) -> Option<&str> {
        self.expanded
            .as_ref()
            .and_then(|e| e.words.first().map(String::as_str))
            .or_else(|| self.info.command_name())
    }
    /// Arguments after alias expansion (excluding the command and the cursor word).
    pub fn args(&self) -> Vec<&str> {
        match &self.expanded {
            Some(e) => e.words.iter().skip(1).map(String::as_str).collect(),
            None => self.info.args().iter().map(|w| w.value.as_str()).collect(),
        }
    }
    pub fn token_range(&self) -> Range<usize> {
        self.info.current.range.clone()
    }
}

pub trait CompletionProvider: Send + Sync {
    fn id(&self) -> &'static str;
    fn latency(&self, req: &Request) -> Latency;
    fn applies(&self, req: &Request) -> bool;
    fn complete(&self, req: &Request, cancel: &Cancellation) -> anyhow::Result<Option<Batch>>;
}

/// A ranked candidate ready for display.
#[derive(Clone, Debug, PartialEq)]
pub struct Suggestion {
    pub candidate: Candidate,
    pub source: &'static str,
    pub replace: Range<usize>,
    pub score: i64,
    /// Char indices of `display` that matched the needle, for highlighting.
    pub indices: Vec<u32>,
}

impl Suggestion {
    pub fn group(&self) -> &str {
        self.candidate
            .group
            .as_deref()
            .unwrap_or_else(|| self.candidate.kind.group())
    }
}
