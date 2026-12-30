//! What the person at the computer sees of a visiting program, and what they decide: the
//! Island with its card and steps, the screen brackets, the double Esc.

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use wingmode_agent::{
    FlightEvent, FlightReport, Logbook, Operator, Outcome, PhysicalApproval, ReviewRequest,
};
use wingmode_core::{MonitorInfo, RiskClass, app_name, escape_untrusted_text};
use wingmode_input::{Handover, PhysicalPress, physical_press_since};
use wingmode_mcp::server::Job;
use wingmode_overlay::island::{Caption, FlySteps, IslandHit, IslandView, Speaker, Tone};
use wingmode_overlay::{AeroEvent, AeroState, AeroSurface, Overlay};

/// A card nobody answers is a no after this long, as in the app.
const HOLD_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// Approve ignores presses this soon after the card appears (stray clicks).
const HOLD_SETTLE: Duration = Duration::from_millis(400);
const CARD_POLL: Duration = Duration::from_millis(30);
/// The most of another program's name that a card shows.
const WHO_MAX_CHARS: usize = 24;
/// Between two calls the program thinks. After this long without one it has probably finished,
/// so the Island, the brackets and the input hooks go away.
const QUIET_AFTER: Duration = Duration::from_secs(45);
/// A yes at the door lasts this long after the last call.
const WELCOME_FOR: Duration = Duration::from_secs(30 * 60);
/// How long "You have control" stays on the Island.
const NOTICE_FOR: Duration = Duration::from_millis(2500);

/// Where the Island sits, in physical pixels: under the app's own mark if the app runs too.
const TOP: f32 = 47.0;
const BELOW_THE_APP: f32 = 52.0;

/// The program the person let in.
struct Guest {
    who: String,
    last: Instant,
    log: Logbook,
    calls: u32,
    actions: u32,
}

#[derive(Default)]
pub struct Person {
    island: Option<AeroSurface>,
    shown: Option<AeroState>,
    overlay: Option<Overlay>,
    handover: Option<Handover>,
    guest: Option<Guest>,
    /// Anchor and scale of the Island.
    spot: (i32, i32, f32),
    last_call: Option<Instant>,
    notice_until: Option<Instant>,
}

impl Person {
    /// Gets the screen furniture out before a call.
    pub fn arrive(&mut self, on: &MonitorInfo) {
        let app_runs = wingmode_overlay::app_is_running();
        let top = if app_runs { TOP + BELOW_THE_APP } else { TOP };
        self.spot = (
            on.bounds.x + on.bounds.w / 2,
            on.bounds.y + (top * on.scale).round() as i32,
            on.scale,
        );
        self.notice_until = None;
        if self.handover.is_none() {
            self.handover = Handover::start()
                .map_err(|e| tracing::warn!("handover hooks unavailable, watching Esc only: {e}"))
                .ok();
        }
        if self.island.is_none() {
            self.island = AeroSurface::start(|| {})
                .map_err(|e| tracing::warn!("no Island: {e}"))
                .ok();
        }
        match &self.overlay {
            Some(o) => o.set_monitor(on.bounds, on.scale),
            None => {
                self.overlay = Overlay::start(on.bounds, on.scale)
                    .map_err(|e| tracing::warn!("no overlay: {e}"))
                    .ok();
            }
        }
    }

    /// Looks after the person between two calls. `true` when the furniture was put away.
    pub fn between_calls(&mut self) -> bool {
        if let Some(until) = self.notice_until
            && Instant::now() >= until
        {
            self.notice_until = None;
            self.put_away();
            return true;
        }
        let Some(last) = self.last_call else {
            return false;
        };
        let stop = self.events().any(|e| {
            matches!(
                e,
                AeroEvent::Click(IslandHit::Stop | IslandHit::Dismiss) | AeroEvent::Escape
            )
        });
        if stop || self.taken() {
            self.show_the_door();
        } else if last.elapsed() > QUIET_AFTER {
            self.last_call = None;
            self.put_away();
            return true;
        }
        false
    }

    /// The server is gone.
    pub fn leave(&mut self) {
        self.goodbye(Outcome::Done);
        self.put_away();
    }

    fn put_away(&mut self) {
        self.shown = None;
        self.island = None;
        self.overlay = None;
        self.handover = None;
    }

    /// The person took the controls: the program must ask to come in again.
    fn show_the_door(&mut self) {
        self.goodbye(Outcome::Stopped);
        self.last_call = None;
        self.frame(false);
        self.show(
            IslandView::Notice {
                text: "You have control".into(),
                tone: Tone::Ice,
            },
            true,
        );
        self.notice_until = Some(Instant::now() + NOTICE_FOR);
    }

    /// Ends the visit in the flight log.
    fn goodbye(&mut self, outcome: Outcome) {
        if let Some(g) = self.guest.take() {
            g.log.finish(&Ok(FlightReport {
                outcome,
                steps: g.calls,
                actions: g.actions,
                usage: Default::default(),
                answer: String::new(),
            }));
        }
    }

    fn taken(&self) -> bool {
        match &self.handover {
            Some(h) => h.taken().is_some(),
            None => wingmode_input::escape_down(),
        }
    }

    fn events(&self) -> impl Iterator<Item = AeroEvent> + '_ {
        std::iter::from_fn(|| self.island.as_ref()?.try_recv())
    }

    /// The frame round the screen: up while the program has the controls.
    fn frame(&self, on: bool) {
        if let Some(o) = &self.overlay {
            o.show(on);
        }
    }

    fn show(&mut self, view: IslandView, passthrough: bool) {
        let (anchor_x, top_y, scale) = self.spot;
        let state = AeroState {
            view,
            anchor_x,
            top_y,
            scale,
            animate: wingmode_overlay::animations_enabled(),
            passthrough,
        };
        if let Some(i) = &self.island
            && self.shown.as_ref() != Some(&state)
        {
            i.show(state.clone());
            self.shown = Some(state);
        }
    }
}

/// A question on the Island.
struct Card {
    kicker: String,
    meta: String,
    question: String,
    verb: String,
    danger: bool,
}

/// The person during one call.
pub struct Op<'a> {
    p: &'a mut Person,
    job: &'a Job,
    /// A whole flight has its own entry in the flight log.
    flight: Option<Logbook>,
    step: String,
    act: String,
    caption: Option<String>,
    said: Vec<String>,
    /// The person took the controls while a card was up.
    stopped: bool,
}

impl<'a> Op<'a> {
    pub fn new(p: &'a mut Person, job: &'a Job) -> Self {
        Self {
            step: format!("{} is looking", job.who),
            p,
            job,
            flight: None,
            act: String::new(),
            caption: None,
            said: Vec::new(),
            stopped: false,
        }
    }

    /// The person let this program in, and it has not been away for long.
    pub fn allowed(&mut self) -> bool {
        // Taken back since the last call.
        if self.p.taken() {
            self.p.show_the_door();
        }
        let ok = self
            .p
            .guest
            .as_ref()
            .is_some_and(|g| g.who == self.job.who && g.last.elapsed() < WELCOME_FOR);
        if !ok {
            self.p.goodbye(Outcome::Done);
        }
        ok
    }

    /// Asks the person to let the program in.
    pub fn ask_to_enter(&mut self) -> bool {
        self.p.notice_until = None;
        if let Some(h) = &self.p.handover {
            h.reset();
        }
        let who = escape_untrusted_text(&self.job.who);
        let yes = self
            .ask(&Card {
                kicker: "A program asks".into(),
                meta: "You can take the controls back any time: Esc twice".into(),
                question: format!("Let {who} see and use this PC?"),
                verb: "Allow".into(),
                danger: false,
            })
            .is_some();
        if yes {
            self.p.guest = Some(Guest {
                log: Logbook::begin(
                    &format!("{} at the controls (MCP)", self.job.who),
                    &self.job.who,
                    true,
                ),
                who: self.job.who.clone(),
                last: Instant::now(),
                calls: 0,
                actions: 0,
            });
        } else {
            self.p.frame(false);
            self.p.put_away();
            self.p.last_call = None;
        }
        yes
    }

    pub fn start_call(&mut self) {
        // Between calls the PC is the person's: they may well be typing to this very program.
        if let Some(h) = &self.p.handover {
            h.forget_touch();
        }
        if let Some(g) = &mut self.p.guest {
            g.calls += 1;
            g.last = Instant::now();
            let n = g.calls;
            g.log.event(&FlightEvent::Step { n });
        }
        self.p.last_call = Some(Instant::now());
        self.working();
    }

    pub fn end_call(&mut self) {
        let now = Instant::now();
        if let Some(g) = &mut self.p.guest {
            g.last = now;
            self.p.last_call = Some(now);
            self.step = format!("{} is thinking", self.job.who);
            self.act.clear();
            // No action runs now, so the Stop button may take clicks.
            self.draw(false);
        }
    }

    pub fn taken_over(&mut self) {
        self.p.show_the_door();
    }

    pub fn begin_flight(&mut self, task: &str, model: &str) {
        self.flight = Some(Logbook::begin(task, model, true));
        self.step = "Looking at the screen".into();
        self.working();
    }

    pub fn flight_id(&self) -> Option<i64> {
        self.flight.as_ref().and_then(Logbook::flight_id)
    }

    /// Closes the flight's log. Returns what Wingmode said on the way.
    pub fn end_flight(&mut self, r: &wingmode_core::Result<FlightReport>) -> Vec<String> {
        if let Some(log) = self.flight.take() {
            log.finish(&match r {
                Ok(r) => Ok(r.clone()),
                Err(e) => Err(e.to_string()),
            });
        }
        std::mem::take(&mut self.said)
    }

    fn working(&mut self) {
        self.job.status(self.step.clone());
        self.p.frame(true);
        self.draw(true);
    }

    fn draw(&mut self, passthrough: bool) {
        let (calls, actions) = self
            .p
            .guest
            .as_ref()
            .map_or((0, 0), |g| (g.calls, g.actions));
        let view = IslandView::Fly {
            step: escape_untrusted_text(&self.step),
            count: calls.to_string(),
            actions,
            progress: (1.0 - (-(calls as f32) / 8.0).exp()).min(0.92),
            caption: self.caption.as_ref().map(|t| Caption {
                who: Speaker::Wingmode,
                text: escape_untrusted_text(t),
                lit: None,
            }),
            steps: FlySteps {
                asked: escape_untrusted_text(&self.job.who),
                rows: Vec::new(),
                act: escape_untrusted_text(&self.act),
            },
            passthrough,
            speaking: false,
        };
        self.p.show(view, passthrough);
    }

    /// Puts a card up and waits. The answer counts only with a press of the person's own hand.
    fn ask(&mut self, card: &Card) -> Option<PhysicalPress> {
        // Without a card there is no yes.
        self.p.island.as_ref()?;
        self.job.status(format!(
            "Waiting for the person to answer: {}",
            card.question
        ));
        self.p.frame(false);
        // Presses on what was there before do not count.
        self.p.events().for_each(drop);
        let shown = Instant::now();
        let gone = self.job.cancelled();
        loop {
            let age = shown.elapsed();
            let left = HOLD_TIMEOUT.saturating_sub(age);
            let settled = age >= HOLD_SETTLE;
            self.p.show(
                IslandView::Hold {
                    kicker: card.kicker.clone(),
                    meta: card.meta.clone(),
                    question: card.question.clone(),
                    lit: None,
                    verb: card.verb.clone(),
                    danger: card.danger,
                    settled,
                    reply: String::new(),
                    listening: false,
                    level: 0.0,
                    hint: "Only your own click counts".into(),
                    countdown: (left.as_secs_f32() / HOLD_TIMEOUT.as_secs_f32() * 100.0).round()
                        / 100.0,
                    speaking: false,
                },
                false,
            );
            let mut answer = None;
            for e in self.p.events() {
                match e {
                    AeroEvent::Click(IslandHit::Approve) | AeroEvent::Submit if settled => {
                        answer = Some(true);
                    }
                    AeroEvent::Click(IslandHit::Cancel | IslandHit::Dismiss)
                    | AeroEvent::Escape => answer = Some(false),
                    _ => {}
                }
            }
            if answer.is_none() && self.p.taken() {
                self.stopped = true;
                return None;
            }
            if let Some(yes) = answer {
                // Answering is not taking the controls.
                if let Some(h) = &self.p.handover {
                    h.reset();
                }
                return if yes {
                    physical_press_since(shown)
                } else {
                    None
                };
            }
            if left.is_zero() || gone.load(Ordering::SeqCst) {
                return None;
            }
            std::thread::sleep(CARD_POLL);
        }
    }
}

impl Operator for Op<'_> {
    fn confirm(&mut self, req: &ReviewRequest) -> Option<PhysicalApproval> {
        let app = wingmode_input::foreground().map(|f| app_name(&f.app));
        // What a yes does comes first: the name is the other program's own, as long as it likes.
        let who: String = self.job.who.chars().take(WHO_MAX_CHARS).collect();
        let meta: Vec<String> = [Some(req.deed.clone()), Some(who), app]
            .into_iter()
            .flatten()
            .filter(|s| !s.is_empty())
            .map(|s| escape_untrusted_text(&s))
            .collect();
        let press = self.ask(&Card {
            kicker: "Needs your OK".into(),
            meta: meta.join(" · "),
            question: escape_untrusted_text(&req.question),
            verb: req.class.verb().into(),
            danger: matches!(req.class, RiskClass::Delete | RiskClass::Pay),
        });
        self.working();
        PhysicalApproval::from_press(press?, req)
    }

    fn stop_requested(&mut self) -> bool {
        self.stopped || self.job.cancelled().load(Ordering::SeqCst) || self.p.taken()
    }

    fn touched(&mut self) -> bool {
        self.p.handover.as_ref().is_some_and(|h| h.touched())
    }

    fn event(&mut self, ev: FlightEvent<'_>) {
        match (&mut self.flight, &mut self.p.guest) {
            (Some(log), _) => log.event(&ev),
            (None, Some(g)) => g.log.event(&ev),
            (None, None) => {}
        }
        match ev {
            FlightEvent::Waypoint { text, .. } => {
                self.step = text.to_string();
                self.working();
            }
            FlightEvent::Act { deed, .. } => {
                if let Some(g) = &mut self.p.guest {
                    g.actions += 1;
                }
                self.act = deed.to_string();
                self.draw(true);
            }
            FlightEvent::Say(text) => {
                self.said.push(text.to_string());
                self.caption = Some(text.to_string());
                self.draw(true);
            }
            FlightEvent::Retry { why, .. } => {
                self.caption = Some(why.to_string());
                self.draw(true);
            }
            _ => {}
        }
    }
}
