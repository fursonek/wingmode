//! What Wingmode draws on screen: the Island (its floating UI, see [`island`]) and the frame of
//! volt brackets round the screen while it has the controls.

#[cfg(windows)]
pub mod aero_win;
mod frame;
pub mod island;
#[cfg(windows)]
mod layered;
pub mod mark;
#[cfg(windows)]
mod pace;
#[cfg(windows)]
mod system;
pub mod system_fonts;
mod text;

#[cfg(windows)]
pub use aero_win::{AeroEvent, AeroState, AeroSurface};
#[cfg(windows)]
pub use frame::Overlay;
pub use island::{
    Caption, Caret, FlySteps, FollowUp, HitTarget, IslandHit, IslandView, ListenLabel, ResultTone,
    Speaker, StepRow, StepState, Tone, notch, render_island, typing,
};
#[cfg(windows)]
pub use system::{animations_enabled, app_is_running};
