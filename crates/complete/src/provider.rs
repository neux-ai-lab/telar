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
        }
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
