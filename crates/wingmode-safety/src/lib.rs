//! The safety gate. Every input action the pilot takes needs a [`Permit`], and the only ways
//! to get one are [`Gate::authorize`] (for actions the rules call safe) and [`Gate::approve`]
//! (for a hold the person answered with a real click or key press, a [`PhysicalApproval`]).
//!
//! Classification is deterministic: rules on the action, the foreground app, the web page in
//! it and, from the accessibility tree, what the action lands on and what has the keyboard.
//! The planner's own `hold` line can raise the class,
//! never lower it.
#![forbid(unsafe_code)]

mod code;
mod commands;
mod context;
mod gate;
mod keys;
pub mod lists;
mod policy;
mod press;
mod risk;
mod selection;
#[cfg(test)]
mod ways_round_tests;
mod words;

pub use context::{Context, Element};
pub use gate::{Decision, Gate, Permit, PhysicalApproval, ReviewRequest};
pub use policy::Policy;
pub use risk::{Assessment, classify, is_denied, page_is_denied};
pub use selection::Picked;
pub use words::is_plain_answer;
