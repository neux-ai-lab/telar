pub mod backend;
pub mod colors;
pub mod keys;
pub mod view;

pub use backend::{Backend, GridSize, SpawnOptions};
pub use view::{TermStyle, TerminalEvent, TerminalView, cursor_style};
