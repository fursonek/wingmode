//! Runs one flight on a worker thread and reports to the UI over a channel.
//!
//! The worker owns everything that touches the desktop (capture, input, the handover hooks)
//! and drives the overlay; the UI only shows what it is told and answers holds.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use wingmode_agent::{
    FlightEvent, FlightOptions, FlightReport, Logbook, Operator, Outcome, PhysicalApproval,
    ReviewRequest, TierPolicy, fly,
};
use wingmode_core::{RiskClass, Usage};
use wingmode_models::{AnyProvider, Claude, ClaudeConfig, OpenAiCompat, OpenAiCompatConfig};
use wingmode_overlay::{Overlay, OverlayState};

use crate::settings::Settings;

/// The person's answer at a hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoldAnswer {
    Approve,
    /// Stop and hand the controls to the person.
    EditFirst,
    Cancel,
}

pub struct HoldRequest {
    pub class: RiskClass,
    pub question: String,
    /// The input action the hold covers, as an action line.
    pub next: Option<String>,
    /// Why the safety rules held.
    pub why: String,
    pub waypoint: u32,
    /// The waypoint's words, if it has some.
    pub waypoint_text: Option<String>,
    /// The app in front when the card went up, as its exe name.
    pub app: Option<String>,
    /// When the card went up; it cancels by itself after [`HOLD_TIMEOUT`].
    pub shown: Instant,
    reply: Sender<HoldAnswer>,
}

/// A hold nobody answers is a no after this long.
pub const HOLD_TIMEOUT: Duration = Duration::from_secs(5 * 60);

impl HoldRequest {
    /// A hold nobody waits on, for `--demo`.
    pub fn detached(class: RiskClass, question: &str, next: Option<&str>, waypoint: u32) -> Self {
        Self {
            class,
            question: question.into(),
            next: next.map(Into::into),
            why: "\"Send\" sends (matched \"send\")".into(),
            waypoint,
            waypoint_text: Some("Write the reply".into()),
            app: Some("olk.exe".into()),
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
        lines: Vec<String>,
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
    Hold(HoldRequest),
    Finished {
        result: Result<FlightReport, String>,
        /// The person took the controls (input, Esc, Stop or "Edit first").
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
    pub api_key: Option<String>,
    /// Earlier flights of this session, summed up.
    pub earlier: Vec<String>,
}

fn provider(cfg: &FlightConfig) -> wingmode_core::Result<AnyProvider> {
    // A developer override: an OpenAI-compatible endpoint from the environment.
    if std::env::var("WINGMODE_BASE_URL").is_ok_and(|v| !v.is_empty()) {
        return AnyProvider::from_env_with(|kind| match kind {
            wingmode_models::ProviderKind::Claude => cfg.api_key.clone(),
            wingmode_models::ProviderKind::OpenAiCompat => {
                wingmode_config::Secret::OpenAi.get().ok().flatten()
            }
        });
    }
    let choice = cfg.settings.provider_choice();
    if choice.id == "claude" {
        let mut c = ClaudeConfig::from_env();
        c.model = cfg.settings.model.clone();
        c.effort = cfg.settings.effort.clone();
        c.api_key = cfg.api_key.clone();
        return Ok(AnyProvider::Claude(Claude::new(c)?));
    }
    let api_key = cfg
        .api_key
        .clone()
        .or_else(|| wingmode_config::Secret::OpenAi.get().ok().flatten());
    let oc = OpenAiCompatConfig {
        base_url: cfg.settings.active_base_url().to_string(),
        api_key,
        model: cfg.settings.active_model().to_string(),
        timeout: Duration::from_secs(45),
    };
    Ok(AnyProvider::OpenAiCompat(OpenAiCompat::new(oc)?))
}

struct AppOperator<'a> {
    tx: Sender<FromFlight>,
    stop: Arc<AtomicBool>,
    overlay: Option<&'a Overlay>,
    handover: Option<&'a wingmode_input::Handover>,
    waypoint: u32,
    waypoint_text: Option<String>,
    repaint: Arc<dyn Fn() + Send + Sync>,
    log: Logbook,
}

impl AppOperator<'_> {
    fn send(&self, m: FromFlight) {
        let _ = self.tx.send(m);
        (self.repaint)();
    }

    fn show_agent(&self) {
        if let Some(o) = self.overlay {
            o.set(OverlayState::Agent {
                waypoint: self.waypoint_text.clone(),
            });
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
        if let Some(o) = self.overlay {
            o.set(OverlayState::Hold {
                question: req.question.clone(),
            });
        }
        let (reply, answer) = mpsc::channel();
        self.send(FromFlight::Hold(HoldRequest {
            class: req.class,
            question: req.question.clone(),
            next: Some(req.action.to_string()),
            why: req.why.clone(),
            waypoint: self.waypoint,
            waypoint_text: self.waypoint_text.as_ref().map(|t| {
                t.split_once(" · ")
                    .map_or(t.as_str(), |(_, words)| words)
                    .to_string()
            }),
            app: wingmode_input::foreground().map(|f| f.app),
            shown: Instant::now(),
            reply,
        }));
        let a = answer.recv().unwrap_or(HoldAnswer::Cancel);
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
                    self.show_agent();
                } else {
                    self.send(FromFlight::Say(
                        "No physical click or key press was seen, so the hold stays a no.".into(),
                    ));
                }
                yes
            }
            HoldAnswer::EditFirst => {
                self.stop.store(true, Ordering::SeqCst);
                None
            }
            HoldAnswer::Cancel => None,
        }
    }

    fn stop_requested(&mut self) -> bool {
        self.stop.load(Ordering::SeqCst) || self.taken()
    }

    fn event(&mut self, ev: FlightEvent<'_>) {
        self.log.event(&ev);
        match ev {
            FlightEvent::Step { n } => self.send(FromFlight::Step(n)),
            FlightEvent::Planned {
                actions,
                usage,
                model,
                ..
            } => self.send(FromFlight::Planned {
                lines: actions.iter().map(|a| a.to_string()).collect(),
                usage,
                model_ms: model.as_millis() as u64,
            }),
            FlightEvent::Waypoint { n, text } => {
                self.waypoint = n;
                self.waypoint_text = Some(format!("WP {n:02} · {text}"));
                self.show_agent();
                self.send(FromFlight::Waypoint {
                    n,
                    text: text.to_string(),
                });
            }
            FlightEvent::Act(a) => self.send(FromFlight::Act(a.to_string())),
            FlightEvent::Skipped { action, why } => self.send(FromFlight::Skipped {
                action: action.to_string(),
                why: why.to_string(),
            }),
            FlightEvent::Say(s) => self.send(FromFlight::Say(s.to_string())),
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
            let fail = |e: String| FromFlight::Finished {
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
                Err(e) => return send(fail(e.to_string())),
            };
            let provider = match provider(&cfg) {
                Ok(p) => p,
                Err(e) => return send(fail(e.to_string())),
            };
            if let AnyProvider::Claude(c) = &provider
                && let Err(e) = rt.block_on(c.check_credentials())
            {
                return send(fail(e.to_string()));
            }
            if let AnyProvider::Claude(c) = &provider {
                rt.spawn(c.warm());
            }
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
    let finish = |result: Result<FlightReport, String>, taken_over: bool, log_id: Option<i64>| {
        let _ = tx.send(FromFlight::Finished {
            result,
            taken_over,
            log_id,
        });
        repaint();
    };
    let mon_idx = wingmode_capture::foreground_monitor_index();
    let mut screen = match wingmode_capture::open_best(mon_idx) {
        Ok(s) => s,
        Err(e) => return finish(Err(e.to_string()), false, None),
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
        o.set(OverlayState::Agent { waypoint: None });
    }
    // The key or click that started the flight is not a takeover.
    if let Some(h) = &handover {
        std::thread::sleep(Duration::from_millis(250));
        h.reset();
    }

    let opts = FlightOptions {
        live,
        max_steps: cfg.settings.max_steps,
        tier: match cfg.settings.sees.as_str() {
            "pixels" => TierPolicy::Pixels,
            "both" => TierPolicy::Both,
            "tree" => TierPolicy::Tree,
            _ => TierPolicy::Auto,
        },
        reflex: cfg.settings.reflex,
        earlier: cfg.earlier.clone(),
        ..FlightOptions::new(cfg.task.clone())
    };
    let mut op = AppOperator {
        tx: tx.clone(),
        stop: stop.clone(),
        overlay: overlay_ref,
        handover: handover.as_ref(),
        waypoint: 0,
        waypoint_text: None,
        repaint: repaint.clone(),
        log: Logbook::begin(&cfg.task, provider.model(), live),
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
    let result = result.map_err(|e| e.to_string());
    std::mem::replace(&mut op.log, Logbook::off()).finish(&result);
    drop(op);
    drop(handover);
    if let Some(o) = overlay_ref {
        // Control always comes back to the person at the end of a live flight.
        o.set(OverlayState::You);
    }
    tracing::info!(secs = started.elapsed().as_secs_f64(), "flight ended");
    finish(result, taken_over, log_id);
}

/// Checks a key against Claude on a worker thread; `done` gets the verdict.
pub fn test_key(
    key: Option<String>,
    settings: &Settings,
    done: impl FnOnce(Result<(), String>) + Send + 'static,
) {
    let provider_id = settings.provider_choice().id;
    let model = settings.active_model().to_string();
    let base_url = settings.active_base_url().to_string();
    std::thread::spawn(move || {
        let result = (|| {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| e.to_string())?;
            if provider_id == "claude" {
                let mut c = ClaudeConfig::from_env();
                c.model = model;
                c.api_key = key;
                c.timeout = Duration::from_secs(15);
                let claude = Claude::new(c).map_err(|e| e.to_string())?;
                rt.block_on(claude.test_key()).map_err(|e| match e {
                    wingmode_core::Error::Model(m) => m,
                    e => e.to_string(),
                })
            } else {
                use wingmode_core::{PlanRequest, Provider};
                let oc = OpenAiCompatConfig {
                    base_url,
                    api_key: key,
                    model,
                    timeout: Duration::from_secs(15),
                };
                let client = OpenAiCompat::new(oc).map_err(|e| e.to_string())?;
                let req = PlanRequest {
                    system: "Reply with: done".into(),
                    user: "ping".into(),
                    image_jpeg: None,
                    max_tokens: 16,
                };
                rt.block_on(client.plan(&req))
                    .map(|_| ())
                    .map_err(|e| match e {
                        wingmode_core::Error::Model(m) => m,
                        e => e.to_string(),
                    })
            }
        })();
        done(result);
    });
}
