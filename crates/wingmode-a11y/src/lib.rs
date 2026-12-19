//! Accessibility-tree snapshots. See README.md for the design.

#[cfg(windows)]
pub mod win;

#[cfg(windows)]
pub use win::{UiaTree, find_window};

/// Most elements a snapshot lists.
pub const MAX_ELEMENTS: usize = 300;
