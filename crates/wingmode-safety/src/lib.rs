//! The safety gate. Every input action the pilot takes needs a [`Permit`], and the only ways
//! to get one are [`Gate::authorize`] (for actions the rules call safe) and [`Gate::approve`]
//! (for a hold the person answered with a real click or key press, a [`PhysicalApproval`]).
//!
//! Classification is deterministic: rules on the action, the foreground app and, from the
//! accessibility tree, the target element. The planner's own `hold` line can raise the class,
//! never lower it.
#![forbid(unsafe_code)]

mod gate;
pub mod lists;
mod risk;

pub use gate::{Decision, Gate, Permit, PhysicalApproval, ReviewRequest};
pub use risk::{Assessment, Context, Element, classify};
