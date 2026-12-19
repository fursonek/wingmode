//! Writes flight events to the flight log.

use wingmode_flightlog::{Recorder, Store};

use crate::loop_v0::{FlightEvent, FlightReport, Outcome};

/// The flight log for one flight. Every method is best effort: a log failure never stops a
/// flight.
pub struct Logbook(Option<Recorder>, &'static str);

impl Logbook {
    /// Opens the default flight log and starts a flight in it.
    pub fn begin(task: &str, model: &str, live: bool) -> Self {
        let rec = Store::open_default()
            .map_err(|e| tracing::warn!("{e}"))
            .ok()
            .and_then(|s| {
                Recorder::begin(s, task, model, live)
                    .map_err(|e| tracing::warn!("{e}"))
                    .ok()
            });
        Self(rec, "pixels")
    }

    /// A logbook that writes nothing.
    pub fn off() -> Self {
        Self(None, "pixels")
    }

    pub fn with(rec: Recorder) -> Self {
        Self(Some(rec), "pixels")
    }

    pub fn flight_id(&self) -> Option<i64> {
        self.0.as_ref().map(Recorder::flight_id)
    }

    pub fn event(&mut self, ev: &FlightEvent<'_>) {
        let Some(r) = &mut self.0 else { return };
        let tier = self.1;
        match ev {
            FlightEvent::Step { n } => r.step(*n),
            FlightEvent::Waypoint { n, text } => r.waypoint(*n, text),
            FlightEvent::Gate {
                action,
                class,
                verdict,
                why,
            } => r.decision(action, tier, class.as_str(), verdict.as_str(), why),
            FlightEvent::Skipped { action, why } => r.skipped(action, why),
            FlightEvent::Planned { tier, .. } | FlightEvent::Tier(tier) => self.1 = tier,
            FlightEvent::Act(_) | FlightEvent::Say(_) => {}
        }
    }

    pub fn finish(self, result: &Result<FlightReport, String>) {
        let Self(Some(r), _) = self else { return };
        match result {
            Ok(rep) => r.finish(
                outcome_word(&rep.outcome),
                rep.steps,
                rep.actions,
                rep.usage,
                None,
            ),
            Err(e) => r.finish("error", 0, 0, Default::default(), Some(e)),
        }
    }
}

pub fn outcome_word(o: &Outcome) -> &'static str {
    match o {
        Outcome::Done => "done",
        Outcome::DryRun => "preview",
        Outcome::MaxSteps => "step limit",
        Outcome::Stopped => "you took the controls",
        Outcome::Declined => "declined",
        Outcome::Stuck => "stuck",
    }
}
