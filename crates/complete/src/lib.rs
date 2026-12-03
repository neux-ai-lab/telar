//! Completion engine for the composer: shell-aware parsing, pluggable providers,
//! fuzzy ranking, history and the Carapace sidecar. Pure Rust, no UI; the app owns
//! threading (instant providers inline, async providers on a background executor).
pub mod cache;
pub mod context;
pub mod engine;
pub mod highlight;
pub mod history;
pub mod parse;
pub mod provider;
pub mod providers;
pub mod quote;
pub mod rank;
pub mod sidecar;

pub use context::{ShellContext, ShellKind};
pub use engine::{Engine, EngineConfig, Response};
pub use highlight::{Highlight, HlKind};
pub use history::{HistoryEntry, HistoryIndex};
pub use parse::{LineInfo, TokenKind, Word};
pub use provider::{
    Batch, Cancellation, Candidate, CompletionProvider, Kind, Latency, Request, Suggestion,
};
pub use providers::agents::{AgentSpec, SessionSource};
