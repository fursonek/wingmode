//! The pilot. M1 ships `loop_v0`: a step loop over screenshots. M2 replaces it with the
//! state machine and flight tiers.
#![forbid(unsafe_code)]

pub mod logbook;
pub mod loop_v0;
pub mod reflex;
pub mod settle;
pub mod trace;

pub use logbook::Logbook;
pub use loop_v0::{
    FlightEvent, FlightOptions, FlightReport, Operator, Outcome, TierPolicy, Verdict, fly,
};
pub use trace::Trace;
pub use wingmode_safety::{PhysicalApproval, Policy, ReviewRequest};
