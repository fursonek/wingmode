//! The on-screen overlay that says who is flying: volt screen brackets and the
//! "Wingmode has control" badge while Wingmode acts, "Holding · your OK" while it waits,
//! and "You have control" when the person takes over.

pub mod draw;
pub mod mark;
#[cfg(windows)]
pub mod win;

pub use draw::{OrbKind, OverlayState, render, render_orb, render_orb_phase};
#[cfg(windows)]
pub use win::{OrbOverlay, OrbPlacement, Overlay};
