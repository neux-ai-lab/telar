//! Built-in providers. Each is independent; the engine decides when it runs.
pub mod agents;
pub mod alias;
pub mod carapace;
pub mod commands;
pub mod env;
pub mod files;

/// Provider weights (higher wins ties between equally good matches).
pub mod weight {
    pub const AGENT: i32 = 60;
    pub const CARAPACE: i32 = 50;
    pub const ALIAS: i32 = 40;
    pub const FILES: i32 = 30;
    pub const COMMANDS: i32 = 20;
    pub const ENV: i32 = 10;
}
