//! A flight as the app sees it: starting one, following its messages, stopping it, answering its
//! holds, and the words for how it ended.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;

use wingmode_core::Error;
use wingmode_models::Setup;

use super::WingmodeApp;
use super::settings::Tab;
use crate::flight::{self, FlightConfig, FromFlight, HoldAnswer};
use crate::model::{Ending, Fix, Log, Waypoint, error_ending, shortened};

impl WingmodeApp {
    pub(super) fn flying(&self) -> bool {
        self.flight.is_some() || self.demo_flying
    }

    /// Keeps a summary of a finished flight that did or said something: the last six, from the
    /// last 30 minutes, go to the next flight as context. The newest keeps its whole answer
    /// ("now in English").
    pub(super) fn remember_flight(&mut self, end: &Ending) {
        let only_a_plan = !self.log.live && self.log.answer.is_empty();
        if only_a_plan || self.log.task.is_empty() {
            return;
        }
        for (s, _) in &mut self.earlier {
            *s = shortened(s, 600);
        }
        let mut s = format!("\"{}\": {}", self.log.task, end.text);
        if !self.log.answer.is_empty() {
            let said = shortened(&self.log.answer, 6000);
            s.push_str(&format!(" Wingmode said: {said}"));
        }
        self.earlier.push((s, Instant::now()));
        self.earlier
            .retain(|(_, at)| at.elapsed() < std::time::Duration::from_secs(30 * 60));
        let extra = self.earlier.len().saturating_sub(6);
        self.earlier.drain(..extra);
    }

    pub(super) fn start(&mut self, ctx: &egui::Context) {
        let task = self.task.trim().to_string();
        if task.is_empty() || self.flying() {
            return;
        }
        let now = ctx.input(|i| i.time);
        self.sync_settings();
        // While the sign-in is still being looked for, the flight itself finds out.
        if self.setup.is_ok() && !self.has_key() && self.signing.is_none() {
            self.open_page(Tab::Model, now);
            self.key_note = Some((format!("Add your {} key to fly.", self.service()), true));
            return;
        }
        self.log = Log {
            task: task.clone(),
            started: Some(Instant::now()),
            live: self.settings.live,
            price: self.setup.as_ref().ok().and_then(Setup::price),
            ..Log::default()
        };
        let setup = match &self.setup {
            Ok(s) => s.clone(),
            Err(e) => {
                self.log.ending = Some(error_ending(e));
                self.log.ended = Some(0.0);
                self.card = true;
                self.card_since = now;
                return;
            }
        };
        self.recall = None;
        // The task lives on in the log and the recents (↑); the field is ready for the next
        // one, so a spoken follow-up is not glued onto the last task.
        self.task.clear();
        self.typed.clear();
        self.recents.retain(|r| r != &task);
        self.recents.insert(0, task.clone());
        self.copied_at = None;
        self.show_trace = false;
        self.voice_flight = std::mem::take(&mut self.next_from_voice);
        if self.voice_flight && self.settings.speak {
            // Load the voice now: the hold or the result will be said without a wait.
            self.speech.warm(self.voice_pick());
        }
        self.typing = false;
        self.listen_after = None;
        self.speech.stop();
        self.card = false;
        // Out of the way first: the app the person was in gets the keyboard back, so the flight
        // starts from it (its monitor, its tree).
        if self.window.is_some() {
            self.close_window();
        }
        self.island_keys = false;
        self.shortcut.give_back_focus();
        let c = ctx.clone();
        let repaint: Arc<dyn Fn() + Send + Sync> = Arc::new(move || c.request_repaint());
        self.flight = Some(flight::start(
            FlightConfig {
                task,
                settings: self.settings.clone(),
                setup,
                earlier: self.earlier.iter().map(|(s, _)| s.clone()).collect(),
                only: self.stay_in.clone(),
                toolbox: self
                    .toolbox
                    .clone()
                    .filter(|_| !self.settings.mcp_servers.is_empty()),
            },
            self.overlay.clone(),
            repaint,
        ));
        self.shortcut.flying.store(true, Ordering::SeqCst);
    }

    /// Runs the last task again, live if `live`.
    pub(super) fn again(&mut self, ctx: &egui::Context, live: Option<bool>) {
        if let Some(l) = live {
            self.settings.live = l;
            self.save_settings();
        }
        if !self.log.task.is_empty() {
            self.task = self.log.task.clone();
        }
        self.start(ctx);
    }

    pub(super) fn apply_fix(&mut self, ctx: &egui::Context, fix: Fix) {
        match fix {
            Fix::RunLive => self.again(ctx, Some(true)),
            Fix::TryAgain => self.again(ctx, None),
            Fix::OpenSettings => {
                self.open_page(Tab::Model, ctx.input(|i| i.time));
            }
        }
    }

    pub(super) fn drain(&mut self, ctx: &egui::Context) {
        let Some(f) = &self.flight else { return };
        let mut done = false;
        let mut hold_came = false;
        while let Ok(m) = f.rx.try_recv() {
            match m {
                FromFlight::Started { model, live } => {
                    self.log.model = model;
                    self.log.live = live;
                }
                FromFlight::Step(n) => self.log.step = n,
                FromFlight::Planned {
                    plan,
                    usage,
                    model_ms,
                } => {
                    self.log.last_model_ms = model_ms;
                    self.log.usage.input_tokens += usage.input_tokens;
                    self.log.usage.cached_input_tokens += usage.cached_input_tokens;
                    self.log.usage.output_tokens += usage.output_tokens;
                    if !self.log.live {
                        self.log.show_plan(plan);
                    }
                }
                FromFlight::Waypoint { n, text } => {
                    self.log.finish_current();
                    self.log.waypoints.push(Waypoint {
                        n,
                        text,
                        actions: Vec::new(),
                        started: Instant::now(),
                        took: None,
                    });
                }
                FromFlight::Act(a) => self.log.push_action(a),
                FromFlight::Skipped { action, why } => {
                    self.log.push_action(format!("{action}: skipped, {why}"));
                }
                FromFlight::Say(s) | FromFlight::Retry(s) => {
                    self.log.said.push(crate::model::Line::new(s));
                }
                FromFlight::Why(s) => self.log.why = Some(s),
                FromFlight::Hold(h) => {
                    self.hold = Some(h);
                    hold_came = true;
                }
                FromFlight::Finished {
                    result,
                    taken_over,
                    log_id,
                } => {
                    self.log.log_id = log_id;
                    self.log.finish_current();
                    self.log.ended = self.log.started.map(|s| s.elapsed().as_secs_f32());
                    self.log.ending = Some(ending(&result, taken_over));
                    if let Ok(r) = result {
                        self.log.answer = r.answer;
                    }
                    done = true;
                }
            }
        }
        if hold_came {
            self.card_since = ctx.input(|i| i.time);
            // Enter approves and Esc skips: the Island takes the keyboard for the hold.
            self.shortcut.remember_front();
            self.take_keys = true;
        }
        if done {
            if let Some(end) = self.log.ending.clone() {
                self.remember_flight(&end);
            }
            self.flight = None;
            self.hold = None;
            self.shortcut.flying.store(false, Ordering::SeqCst);
            self.card = true;
            self.card_since = ctx.input(|i| i.time);
            // A preview is its planned steps: they show without asking.
            self.show_trace = !self.log.live;
            self.load_flights();
        }
    }

    pub(super) fn stop_flight(&mut self) {
        if let Some(f) = &self.flight {
            f.stop();
        }
        if self.demo_flying {
            self.demo_flying = false;
            self.card = true;
            self.hold = None;
            self.log.finish_current();
            self.log.ended = self.log.seconds();
            self.log.ending = Some(Ending::ok(
                "You have control. Stopped after 7 actions.",
                Some(Fix::TryAgain),
            ));
        }
    }

    pub(super) fn answer(&mut self, a: HoldAnswer) {
        let hold = self.hold.take();
        if self.demo_flying && a != HoldAnswer::Approve {
            if let Some(h) = hold {
                h.answer(a);
            }
            self.stop_flight();
            return;
        }
        // Give the person's window its focus back BEFORE the flight hears the answer: the
        // flight re-reads that window to check the approved target is still there.
        self.let_go_of_keys();
        if let Some(h) = hold {
            h.answer(a);
        }
    }
}

fn ending(result: &Result<wingmode_agent::FlightReport, Error>, taken_over: bool) -> Ending {
    use wingmode_agent::Outcome::*;
    let r = match result {
        Err(e) => return error_ending(e),
        Ok(r) => r,
    };
    let acts = match r.actions {
        1 => "1 action".to_string(),
        n => format!("{n} actions"),
    };
    match r.outcome {
        Done => Ending::ok(
            match r.steps {
                1 => format!("Done in 1 step, {acts}."),
                n => format!("Done in {n} steps, {acts}."),
            },
            None,
        ),
        DryRun => Ending::ok(
            "Preview only: nothing was touched. Run it to let Wingmode fly this plan.",
            Some(Fix::RunLive),
        ),
        MaxSteps => Ending::ok(
            format!("Stopped at the {}-step limit after {acts}.", r.steps),
            Some(Fix::TryAgain),
        ),
        Stopped => Ending::ok(
            format!("You have control. Stopped after {acts}."),
            Some(Fix::TryAgain),
        ),
        Declined if taken_over => Ending::ok(
            format!("You have control. Stopped after {acts}."),
            Some(Fix::TryAgain),
        ),
        Declined => Ending::ok(
            format!("Cancelled. Nothing more ran after {acts}."),
            Some(Fix::TryAgain),
        ),
        Stuck => Ending::ok(
            format!(
                "Stopped: Wingmode kept repeating itself after {acts}. Try saying it differently, or a stronger model."
            ),
            Some(Fix::TryAgain),
        ),
        OverBudget => Ending::ok(
            format!(
                "Stopped at your spending limit after {acts}. You can raise it in Settings, Flight."
            ),
            Some(Fix::TryAgain),
        ),
    }
}
