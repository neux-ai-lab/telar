pub mod backend;
pub mod blocks;
pub mod colors;
mod events;
pub mod header;
pub mod keys;
mod links;
pub mod shell_integration;
pub mod view;

pub use backend::{Backend, GridSize, SpawnOptions};
pub use view::{TermStyle, TerminalEvent, TerminalView, cursor_style};
