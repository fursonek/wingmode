//! Shared types and traits for Wingmode. No OS code lives here.
#![forbid(unsafe_code)]

pub mod action;
pub mod error;
pub mod frame;
pub mod geometry;
pub mod traits;
pub mod tree;

pub use action::{Action, Chord, Key, Modifier, MouseButton, RiskClass, ScrollDir, Target, TaskOp};
pub use error::{Error, Result};
pub use frame::{Frame, MonitorId, MonitorInfo};
pub use geometry::{Point, Rect};
pub use traits::{
    Foreground, Injector, Motion, PlanReply, PlanRequest, Provider, ScreenSource, Usage,
};
pub use tree::{NoTree, UiElement, UiSnapshot, UiTree};
