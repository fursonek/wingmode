//! The pilot: look, plan, act, check. `pilot` is the flight loop, `reflex` answers simple
//! requests without a model, `settle` waits for the screen, `logbook` and `trace` record.
#![forbid(unsafe_code)]

pub mod logbook;
pub mod pilot;
pub mod reflex;
pub mod settle;
pub mod trace;

pub use logbook::Logbook;
pub use pilot::{
    Acted, Budget, FlightEvent, FlightOptions, FlightReport, Hands, Operator, Outcome, Picture,
    Sight, TierPolicy, Verdict, fly,
};
pub use trace::Trace;
pub use wingmode_safety::{PhysicalApproval, Policy, ReviewRequest};
