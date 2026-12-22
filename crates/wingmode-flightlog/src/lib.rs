//! The flight log: an audit trail of every flight, kept in SQLite on this computer and sent
//! nowhere. Each input action is written with its tier, risk class and the gate's verdict
//! *before* it runs. Text typed into a password field is stored as "typed N characters".

mod store;

pub use store::{
    ActionRow, Ended, FlightDetail, FlightRow, Recorder, Store, WaypointRow, logged_line,
};
