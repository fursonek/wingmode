//! Runs one flight on a worker thread and reports to the UI over a channel.
//!
//! The worker owns everything that touches the desktop (capture, input, the handover hooks)
//! and drives the overlay; the UI only shows what it is told and answers holds.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use wingmode_agent::{
    FlightEvent, FlightOptions, FlightReport, Logbook, Operator, Outcome, PhysicalApproval,
    ReviewRequest, fly,
};
use wingmode_config::Settings;
use wingmode_core::{Action, Error, Provider, RiskClass, Tools, Usage, app_name};
use wingmode_mcp::client::Toolbox;
use wingmode_models::{AnyProvider, Setup};
use wingmode_overlay::Overlay;

use crate::model::PlanLine;

/// The person's answer at a hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoldAnswer {
    Approve,
    Cancel,
}

pub struct HoldRequest {
    pub class: RiskClass,
    pub question: String,
    /// What a yes lets happen, in the safety gate's words.
    pub deed: String,
    /// The app in front when the card went up, by its name.
    pub app: Option<String>,
    /// When the card went up; it cancels by itself after [`HOLD_TIMEOUT`].
    pub shown: Instant,
    reply: Sender<HoldAnswer>,
}

/// A hold nobody answers is a no after this long.
pub const HOLD_TIMEOUT: Duration = Duration::from_secs(5 * 60);

impl HoldRequest {
    /// A hold nobody waits on, for `--demo`.
    pub fn detached(class: RiskClass, question: &str, deed: &str) -> Self {
        Self {
            class,
            question: question.into(),
            deed: deed.into(),
            app: Some(app_name("olk.exe")),
            shown: Instant::now() - Duration::from_secs(48),
            reply: mpsc::channel().0,
        }
    }

    pub fn answer(self, a: HoldAnswer) {
        let _ = self.reply.send(a);
    }
}

/// What the worker tells the UI.
pub enum FromFlight {
    Started {
        model: String,
        live: bool,
    },
    Step(u32),
    Planned {
        plan: Vec<PlanLine>,
        usage: Usage,
        model_ms: u64,
    },
    Waypoint {
        n: u32,
        text: String,
    },
    Act(String),
    Skipped {
        action: String,
        why: String,
    },
    Say(String),
    /// Why a hold came to a no by itself.
    Why(String),
    /// The model could not answer; Wingmode asks again.
    Retry(String),
    Hold(HoldRequest),
    Finished {
        result: Result<FlightReport, Error>,
        /// The person took the controls (Esc twice, or Stop).
        taken_over: bool,
        /// This flight's number in the flight log.
        log_id: Option<i64>,
    },
}

pub struct FlightHandle {
    pub rx: Receiver<FromFlight>,
    stop: Arc<AtomicBool>,
}

impl FlightHandle {
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

pub struct FlightConfig {
    pub task: String,
    pub settings: Settings,
    pub setup: Setup,
    /// Earlier flights of this session, summed up.
    pub earlier: Vec<String>,
    /// The only app the flight may see and touch.
    pub only: Option<String>,
    /// The person's MCP servers.
    pub toolbox: Option<Arc<Toolbox>>,
}

/// How long a flight waits for MCP servers that are still starting.
const TOOLS_PATIENCE: Duration = Duration::from_secs(10);
/// How often a hold looks whether the person stopped the flight instead of answering.
const HOLD_POLL: Duration = Duration::from_millis(40);

struct AppOperator<'a> {
    tx: Sender<FromFlight>,
    stop: Arc<AtomicBool>,
    overlay: Option<&'a Overlay>,
    handover: Option<&'a wingmode_input::Handover>,
    repaint: Arc<dyn Fn() + Send + Sync>,
    log: Logbook,
}

impl AppOperator<'_> {
    fn send(&self, m: FromFlight) {
        let _ = self.tx.send(m);
        (self.repaint)();
    }

    /// The frame round the screen: up while Wingmode has the controls.
    fn frame(&self, on: bool) {
        if let Some(o) = self.overlay {
            o.show(on);
        }
    }

    fn taken(&self) -> bool {
        match self.handover {
            Some(h) => h.taken().is_some(),
            // Without the hooks, fall back to polling Esc.
            None => wingmode_input::escape_down(),
        }
    }
}

impl Operator for AppOperator<'_> {
    fn confirm(&mut self, req: &ReviewRequest) -> Option<PhysicalApproval> {
        self.frame(false);
        let (reply, answer) = mpsc::channel();
        self.send(FromFlight::Hold(HoldRequest {
            class: req.class,
            question: req.question.clone(),
            deed: req.deed.clone(),
            app: wingmode_input::foreground().map(|f| app_name(&f.app)),
            shown: Instant::now(),
            reply,
        }));
        let a = loop {
            match answer.recv_timeout(HOLD_POLL) {
                Ok(a) => break a,
                Err(RecvTimeoutError::Disconnected) => break HoldAnswer::Cancel,
                // Stop, or Esc twice, while the card waits: no answer, and it stays taken.
                Err(RecvTimeoutError::Timeout) if self.stop_requested() => return None,
                Err(RecvTimeoutError::Timeout) => {}
            }
        };
        // Answering with the mouse or keyboard is not taking the controls.
        if let Some(h) = self.handover {
            h.reset();
        }
        match a {
            HoldAnswer::Approve => {
                // Only the person's own click or key press on the card counts as a yes.
                let yes = wingmode_input::physical_press_since(req.shown)
                    .and_then(|p| PhysicalApproval::from_press(p, req));
                if yes.is_some() {
                    self.frame(true);
                } else {
                    self.send(FromFlight::Why(
                        "No physical click or key press was seen, so the hold stays a no.".into(),
                    ));
                }
                yes
            }
            HoldAnswer::Cancel => None,
        }
    }

    fn stop_requested(&mut self) -> bool {
        self.stop.load(Ordering::SeqCst) || self.taken()
    }

    fn touched(&mut self) -> bool {
        self.handover.is_some_and(|h| h.touched())
    }

    fn event(&mut self, ev: FlightEvent<'_>) {
        self.log.event(&ev);
        match ev {
            FlightEvent::Step { n } => {
                // The flight may have moved on to a window on another monitor.
                if let (Some(o), Some((area, scale))) =
                    (self.overlay, wingmode_capture::front_area())
                {
                    o.set_monitor(area, scale);
                }
                self.send(FromFlight::Step(n));
            }
            FlightEvent::Planned {
                actions,
                deeds,
                usage,
                model,
                ..
            } => self.send(FromFlight::Planned {
                plan: actions
                    .iter()
                    .zip(deeds)
                    .filter_map(|(a, deed)| match a {
                        Action::Waypoint(text) => Some(PlanLine::Step(text.clone())),
                        // The card says it already.
                        Action::Say(_) | Action::Done => None,
                        _ => Some(PlanLine::Act(deed.clone())),
                    })
                    .collect(),
                usage,
                model_ms: model.as_millis() as u64,
            }),
            FlightEvent::Waypoint { n, text } => {
                self.send(FromFlight::Waypoint {
                    n,
                    text: text.to_string(),
                });
            }
            FlightEvent::Act { deed, .. } => self.send(FromFlight::Act(deed.to_string())),
            FlightEvent::Skipped { action, why } => self.send(FromFlight::Skipped {
                action: action.deed(None, true),
                why: why.to_string(),
            }),
            FlightEvent::Say(s) => self.send(FromFlight::Say(s.to_string())),
            FlightEvent::Retry { attempt, why } => self.send(FromFlight::Retry(format!(
                "{why} Trying again ({attempt} of 3)."
            ))),
            FlightEvent::Gate { .. } | FlightEvent::Tier(_) => {}
        }
    }
}

/// Starts a flight. `repaint` wakes the UI after every message.
pub fn start(
    cfg: FlightConfig,
    overlay: Option<Arc<Overlay>>,
    repaint: Arc<dyn Fn() + Send + Sync>,
) -> FlightHandle {
    let (tx, rx) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let worker_stop = stop.clone();
    std::thread::Builder::new()
        .name("wingmode-flight".into())
        .spawn(move || {
            let live = cfg.settings.live;
            let send = |m: FromFlight| {
                let _ = tx.send(m);
                repaint();
            };
            let fail = |e: Error| FromFlight::Finished {
                result: Err(e),
                taken_over: false,
                log_id: None,
            };
            // One worker thread, so warming the connection runs beside the first capture.
            let rt = match tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => return send(fail(Error::Other(e.to_string()))),
            };
            let provider = match cfg.setup.connect() {
                Ok(p) => p,
                Err(e) => return send(fail(e)),
            };
            if let Err(e) = rt.block_on(provider.check_credentials()) {
                return send(fail(e));
            }
            rt.spawn(provider.warm());
            send(FromFlight::Started {
                model: provider.model().to_string(),
                live,
            });
            run_flight(
                &cfg,
                live,
                provider,
                overlay,
                tx.clone(),
                worker_stop,
                repaint.clone(),
                &rt,
            );
        })
        .expect("spawn flight thread");
    FlightHandle { rx, stop }
}

#[allow(clippy::too_many_arguments)]
fn run_flight(
    cfg: &FlightConfig,
    live: bool,
    provider: AnyProvider,
    overlay: Option<Arc<Overlay>>,
    tx: Sender<FromFlight>,
    stop: Arc<AtomicBool>,
    repaint: Arc<dyn Fn() + Send + Sync>,
    rt: &tokio::runtime::Runtime,
) {
    let finish = |result: Result<FlightReport, Error>, taken_over: bool, log_id: Option<i64>| {
        let _ = tx.send(FromFlight::Finished {
            result,
            taken_over,
            log_id,
        });
        repaint();
    };
    // A live flight needs the mouse to itself: the command line or an MCP client may have it.
    let controls = if live {
        match wingmode_input::Controls::take() {
            Ok(c) => Some(c),
            Err(e) => return finish(Err(e), false, None),
        }
    } else {
        None
    };
    // The monitor of the window in front, following it if the flight moves to another one.
    let mut screen = match wingmode_capture::Following::open() {
        Ok(s) => s,
        Err(e) => return finish(Err(e), false, None),
    };
    let overlay_ref = if live { overlay.as_deref() } else { None };
    if let Some(o) = overlay_ref {
        let info = wingmode_core::ScreenSource::monitor(&screen);
        o.set_monitor(info.bounds, info.scale);
    }
    let mut input = wingmode_input::SendInputInjector::new();
    let mut tree: Box<dyn wingmode_core::UiTree> = match wingmode_a11y::UiaTree::new() {
        Ok(t) => Box::new(t),
        Err(e) => {
            tracing::warn!("no accessibility tree, using pixels only: {e}");
            Box::new(wingmode_core::NoTree)
        }
    };
    let handover = if live {
        match wingmode_input::Handover::start() {
            Ok(h) => Some(h),
            Err(e) => {
                tracing::warn!("handover hooks unavailable, falling back to Esc: {e}");
                None
            }
        }
    } else {
        None
    };
    if let Some(o) = overlay_ref {
        o.show(true);
    }
    // The key or click that started the flight is not a takeover.
    if let Some(h) = &handover {
        std::thread::sleep(Duration::from_millis(250));
        h.reset();
    }

    let log = Logbook::begin(&cfg.task, provider.model(), live);
    let mut opts = FlightOptions::from_settings(&cfg.task, &cfg.settings, cfg.setup.price());
    opts.earlier = cfg.earlier.clone();
    opts.policy.only = cfg.only.clone();
    if let Some(t) = &cfg.toolbox {
        t.settle(TOOLS_PATIENCE);
        opts.tools = Some(t.clone() as Arc<dyn Tools>);
    }
    if cfg.settings.traces {
        opts.trace = wingmode_agent::trace::new_folder(log.flight_id());
    }
    let mut op = AppOperator {
        tx: tx.clone(),
        stop: stop.clone(),
        overlay: overlay_ref,
        handover: handover.as_ref(),
        repaint: repaint.clone(),
        log,
    };
    let started = Instant::now();
    let result = rt.block_on(fly(
        &mut screen,
        &mut tree,
        &mut input,
        &provider,
        &mut op,
        &opts,
    ));
    let taken_over = stop.load(Ordering::SeqCst)
        || handover.as_ref().is_some_and(|h| h.taken().is_some())
        || matches!(&result, Ok(r) if r.outcome == Outcome::Stopped);
    let log_id = op.log.flight_id();
    std::mem::replace(&mut op.log, Logbook::off()).finish(
        &result
            .as_ref()
            .map(Clone::clone)
            .map_err(ToString::to_string),
    );
    drop(op);
    drop(handover);
    drop(controls);
    if let Some(o) = overlay_ref {
        // Control always comes back to the person at the end of a live flight.
        o.show(false);
    }
    tracing::info!(secs = started.elapsed().as_secs_f64(), "flight ended");
    finish(result, taken_over, log_id);
}
