//! The app: a floating command bar, and under it one panel at a time: the flight log, the review
//! card, settings, the flight history or the welcome.
//!
//! This file holds the state and what the person can do; the panels are drawn in the modules
//! below. The window is one opaque surface that eases to the height of what it shows.

mod aero_bridge;
mod bar;
mod demo;
mod history;
mod log;
mod review;
mod settings;
mod voice;
mod welcome;

use std::sync::atomic::Ordering;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, Key, Stroke};
use wingmode_config::{Secret, mask};
use wingmode_flightlog::{FlightDetail, FlightRow, Store};
use wingmode_overlay::{AeroSurface, OrbKind, OrbOverlay, OrbPlacement, Overlay};

use crate::flight::{
    self, FlightConfig, FlightHandle, FromFlight, HOLD_TIMEOUT, HoldAnswer, HoldRequest,
};
use crate::model::{Ending, Fix, Log, Waypoint, friendly_error};
use crate::settings::Settings;
use crate::style::*;
use crate::tray::{self, TrayCmd};
use crate::widgets::*;
use crate::win::{self, Hwnd, Shortcut};

/// Logical dimensions across the morphing bar states.
pub const WIDTH: f32 = 428.0;
pub const WIDTH_PANEL: f32 = 480.0;
pub const WIDTH_LISTENING: f32 = 216.0;
pub const WIDTH_FLYING: f32 = 280.0;
pub const BAR_HEIGHT: f32 = 40.0;
pub const PILL_HEIGHT: f32 = 32.0;
const ORB_OFFSET_ABOVE_TOP: f32 = 19.0;
/// Grace period after the cursor leaves the idle orb / Ask bar before collapsing back.
const IDLE_HIDE_GRACE: Duration = Duration::from_millis(300);
/// Cursor hit radius around the idle rosette center (logical px).
const IDLE_ORB_HIT_R: f32 = 34.0;
const LOG_MAX_HEIGHT: f32 = 210.0;
/// Logical pixels between the top of the screen and the bar (generous breathing room for the
/// floating rosette so it stays clear of the screen edge and browser tab strips across all DPIs).
const TOP_MARGIN_LOGICAL: f32 = 86.0;

fn top_margin_px(scale: f32) -> i32 {
    (TOP_MARGIN_LOGICAL * scale.max(0.5)).round() as i32
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Panel {
    None,
    Log,
    Settings,
    History,
    Welcome,
    Voice,
}

/// How the app was started:
/// `wingmode-app [--demo NAME] [--monitor N] [--preview] [--background] [task words]`.
#[derive(Default)]
pub struct Launch {
    /// Start this task right away.
    pub task: Option<String>,
    /// Show a made-up state, to look at the UI without flying: log, hold, done, preview, error,
    /// settings, history, recents, welcome, welcome2, welcome3, voice, voice-get, voice-download.
    pub demo: Option<String>,
    /// Open on this monitor (as `wingmode doctor` numbers them), without taking focus.
    pub monitor: Option<usize>,
    /// Preview only for this run, whatever the settings say.
    pub preview: bool,
    /// Start in the tray, window hidden (how Windows starts it).
    pub background: bool,
}

impl Launch {
    pub fn from_args() -> Self {
        let mut l = Launch::default();
        let mut words = Vec::new();
        let mut args = std::env::args().skip(1);
        while let Some(a) = args.next() {
            match a.as_str() {
                "--demo" => l.demo = Some(args.next().unwrap_or_else(|| "log".into())),
                "--monitor" => l.monitor = args.next().and_then(|n| n.parse().ok()),
                "--preview" => l.preview = true,
                "--background" => l.background = true,
                _ => words.push(a),
            }
        }
        if !words.is_empty() {
            l.task = Some(words.join(" "));
        }
        l
    }

    /// Opens beside the person's work: no focus, no shortcut, no tray.
    pub fn quiet(&self) -> bool {
        self.demo.is_some() || self.monitor.is_some()
    }
}

/// The flight history panel's state.
#[derive(Default)]
struct History {
    rows: Vec<FlightRow>,
    open: Option<i64>,
    detail: Option<FlightDetail>,
    confirm_clear: bool,
    error: Option<String>,
}

/// A key test running on a worker thread.
type KeyTest = Arc<Mutex<Option<Result<(), String>>>>;

pub struct WingmodeApp {
    hwnd: Hwnd,
    shortcut: Arc<Shortcut>,
    overlay: Option<Arc<Overlay>>,
    tray: Option<Receiver<TrayCmd>>,
    settings: Settings,
    task: String,
    /// What the person typed, before ↑ ↓ put a recent task in the field.
    typed: String,
    recall: Option<usize>,
    recents: Vec<String>,
    panel: Panel,
    /// When the panel (or the hold) last changed, in egui time, for its entrance.
    panel_since: f64,
    flight: Option<FlightHandle>,
    hold: Option<HoldRequest>,
    log: Log,
    history: History,
    orb: Option<OrbOverlay>,
    last_orb: Option<OrbPlacement>,
    aero: Option<AeroSurface>,
    last_aero: Option<wingmode_overlay::AeroState>,
    aero_focused: bool,
    live_hidden: bool,
    shortcut_focus_aero: bool,
    demo_force_reveal: Option<f32>,
    /// Physical `(center_x, bar_top_y)` where the rosette stays anchored even while the idle bar is hidden.
    orb_anchor: (i32, i32),
    /// Cursor is hovering over the idle rosette or revealed Ask bar.
    idle_hover: bool,
    /// Brief grace window before hiding the hover-revealed Ask bar after the cursor leaves.
    idle_hover_until: Option<Instant>,
    /// Ask bar is explicitly kept open (Ctrl+Space, tray open, or demo).
    idle_pinned: bool,
    /// Bar window is intentionally tucked away in idle orb-only mode.
    idle_hidden: bool,
    /// Raw action trace drawer inside the flight panel (collapsed by default).
    show_trace: bool,
    settings_tab: settings::SettingsTab,
    key: Option<String>,
    key_input: String,
    key_note: Option<(String, bool)>,
    key_test: Option<KeyTest>,
    starts_with_windows: bool,
    welcome_step: usize,
    welcome_since: f64,
    copied_at: Option<Instant>,
    focus_task: bool,
    focus_cancel: bool,
    /// The size last asked of the window (logical pixels).
    width: f32,
    height: f32,
    border: [u8; 3],
    was_focused: bool,
    quiet: bool,
    /// A `--demo` flight that pretends to be in the air.
    demo_flying: bool,
    start_now: bool,
    /// Started with Windows: eframe shows the window after its first frame, so it opens off
    /// screen and goes into the tray right after.
    hide_after_first: bool,
    voice: voice::Voice,
    /// Flights of this session, summed up for follow-ups ("now send that list to Fez").
    earlier: Vec<(String, Instant)>,
}

impl WingmodeApp {
    pub fn new(cc: &eframe::CreationContext<'_>, launch: Launch) -> Self {
        crate::style::install(&cc.egui_ctx);
        set_reduced(!win::animations_enabled());
        let hwnd = win::hwnd_of(cc);
        win::exclude_from_capture(hwnd);
        win::style_window(hwnd, rgb(LINE_STRONG));
        let monitors = wingmode_capture::monitors().unwrap_or_else(|e| {
            tracing::warn!("listing monitors: {e}");
            Vec::new()
        });
        let shortcut = Arc::new(Shortcut::default());
        let quiet = launch.quiet();
        let mut tray_rx = None;
        let orb_area;
        let init_scale = cc.egui_ctx.pixels_per_point();
        let top_px = top_margin_px(init_scale);
        if quiet {
            // A demo or test run stays off the main screen: another monitor, no focus.
            let area = match launch.monitor {
                Some(n) => monitors.get(n),
                None => monitors.iter().find(|m| !m.primary),
            }
            .map_or_else(win::primary_area, |m| m.bounds);
            orb_area = area;
            win::place_top(hwnd, area, top_px);
        } else {
            orb_area = win::primary_area();
            if launch.background {
                win::place_top(
                    hwnd,
                    wingmode_core::Rect::new(-32_000, -32_000, WIDTH as i32, BAR_HEIGHT as i32),
                    0,
                );
            } else {
                win::place_top(hwnd, orb_area, top_px);
            }
            let ctx = cc.egui_ctx.clone();
            win::spawn_shortcut(hwnd, shortcut.clone(), move || ctx.request_repaint());
            let ctx = cc.egui_ctx.clone();
            let pm = wingmode_overlay::mark::app_icon(32);
            tray_rx = Some(tray::spawn(
                hwnd,
                shortcut.clone(),
                wingmode_overlay::mark::to_rgba(&pm),
                32,
                move || ctx.request_repaint(),
            ));
        }
        let orb_anchor = (orb_area.x + orb_area.w / 2, orb_area.y + top_px);
        let overlay = if launch.demo.is_none() {
            monitors
                .iter()
                .find(|m| m.primary)
                .and_then(|m| Overlay::start(m.bounds, m.scale).ok())
                .map(Arc::new)
        } else {
            None
        };

        let orb = OrbOverlay::start().ok();
        let aero_ctx = cc.egui_ctx.clone();
        let aero = AeroSurface::start(move || aero_ctx.request_repaint()).ok();
        let mut settings = Settings::load();
        if launch.preview {
            settings.live = false;
        }
        let key = active_secret(&settings).get().ok().flatten();
        let panel = if !settings.onboarded && launch.task.is_none() {
            Panel::Welcome
        } else if key.is_none() && settings.provider_choice().needs_key && !env_key() {
            Panel::Settings
        } else {
            Panel::None
        };
        let mut app = Self {
            hwnd,
            shortcut,
            overlay,
            tray: tray_rx,
            settings,
            task: String::new(),
            typed: String::new(),
            recall: None,
            recents: Vec::new(),
            panel,
            panel_since: 0.0,
            flight: None,
            hold: None,
            log: Log::default(),
            history: History::default(),
            orb,
            last_orb: None,
            aero,
            last_aero: None,
            aero_focused: false,
            live_hidden: false,
            shortcut_focus_aero: false,
            demo_force_reveal: None,
            orb_anchor,
            idle_hover: false,
            idle_hover_until: None,
            idle_pinned: false,
            idle_hidden: false,
            show_trace: false,
            settings_tab: settings::SettingsTab::default(),
            key,
            key_input: String::new(),
            key_note: None,
            key_test: None,
            starts_with_windows: tray::autostart(),
            welcome_step: 0,
            welcome_since: 0.0,
            copied_at: None,
            focus_task: panel == Panel::None
                && !quiet
                && !launch.background
                && launch.task.is_some(),
            focus_cancel: false,
            width: WIDTH,
            height: 0.0,
            border: rgb(LINE_STRONG),
            was_focused: false,
            quiet,
            demo_flying: false,
            start_now: launch.task.is_some(),
            hide_after_first: (launch.background && !quiet)
                || (panel == Panel::None && !quiet && launch.task.is_none()),
            voice: voice::Voice::default(),
            earlier: Vec::new(),
        };
        if launch.demo.is_none() {
            app.load_history();
        }
        if let Some(t) = launch.task {
            app.task = t;
        }
        if let Some(d) = launch.demo {
            app.demo(&d);
        }
        app
    }

    fn flying(&self) -> bool {
        self.flight.is_some() || self.demo_flying
    }

    fn set_panel(&mut self, ui_time: f64, panel: Panel) {
        if self.panel != panel {
            self.panel = panel;
            self.panel_since = ui_time;
            self.history.confirm_clear = false;
        }
    }

    /// Keeps a one-line summary of a finished live flight: the last six, from the last 30
    /// minutes, go to the next flight as context.
    fn remember_flight(&mut self, end: &Ending) {
        if !self.log.live || self.log.task.is_empty() {
            return;
        }
        let mut s = format!("\"{}\": {}", self.log.task, end.text);
        if let Some(l) = self.log.said.last() {
            s.push_str(&format!(" Wingmode said: {}", l.text));
        }
        self.earlier.push((s, Instant::now()));
        self.earlier
            .retain(|(_, at)| at.elapsed() < std::time::Duration::from_secs(30 * 60));
        let extra = self.earlier.len().saturating_sub(6);
        self.earlier.drain(..extra);
    }

    fn has_key(&self) -> bool {
        !self.settings.provider_choice().needs_key || self.key.is_some() || env_key()
    }

    fn reload_key(&mut self) {
        self.key = active_secret(&self.settings).get().ok().flatten();
        self.key_input.clear();
        self.key_note = None;
        self.key_test = None;
    }

    fn start(&mut self, ctx: &egui::Context) {
        let task = self.task.trim().to_string();
        if task.is_empty() || self.flying() {
            return;
        }
        let now = ctx.input(|i| i.time);
        if !self.has_key() {
            self.set_panel(now, Panel::Settings);
            self.key_note = Some((
                format!(
                    "Add your {} API key to fly.",
                    self.settings.provider_choice().label
                ),
                true,
            ));
            self.show_eframe_window();
            return;
        }
        self.log = Log {
            task: task.clone(),
            started: Some(Instant::now()),
            live: self.settings.live,
            max_steps: self.settings.max_steps,
            ..Log::default()
        };
        self.recall = None;
        // The task lives on in the log and the recents (↑); the field is ready for the next
        // one, so a spoken follow-up is not glued onto the last task.
        self.task.clear();
        self.typed.clear();
        self.recents.retain(|r| r != &task);
        self.recents.insert(0, task.clone());
        self.copied_at = None;
        self.set_panel(
            now,
            if self.settings.live {
                Panel::None
            } else {
                Panel::Log
            },
        );
        let c = ctx.clone();
        let repaint: Arc<dyn Fn() + Send + Sync> = Arc::new(move || c.request_repaint());
        self.flight = Some(flight::start(
            FlightConfig {
                task,
                settings: self.settings.clone(),
                api_key: self.key.clone(),
                earlier: self.earlier.iter().map(|(s, _)| s.clone()).collect(),
            },
            self.overlay.clone(),
            repaint,
        ));
        self.shortcut.flying.store(true, Ordering::SeqCst);
        if self.settings.live {
            // Get out of the way: the overlay shows the flight, and the app the person was in
            // gets the keyboard back.
            self.live_hidden = true;
            self.hide_orb();
            if let Some(a) = &self.aero {
                a.hide();
            }
            win::hide(self.hwnd);
            win::restore_focus(Hwnd(self.shortcut.previous.load(Ordering::SeqCst)));
        }
    }

    /// Runs the last task again, live if `live`.
    fn again(&mut self, ctx: &egui::Context, live: Option<bool>) {
        if let Some(l) = live {
            self.settings.live = l;
            self.settings.save();
        }
        if !self.log.task.is_empty() {
            self.task = self.log.task.clone();
        }
        self.start(ctx);
    }

    fn apply_fix(&mut self, ctx: &egui::Context, fix: Fix) {
        match fix {
            Fix::RunLive => self.again(ctx, Some(true)),
            Fix::TryAgain => self.again(ctx, None),
            Fix::OpenSettings => {
                let now = ctx.input(|i| i.time);
                self.set_panel(now, Panel::Settings);
                self.show_eframe_window();
            }
        }
    }

    fn drain(&mut self, ctx: &egui::Context) {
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
                    lines,
                    usage,
                    model_ms,
                } => {
                    self.log.last_model_ms = model_ms;
                    self.log.usage.input_tokens += usage.input_tokens;
                    self.log.usage.cached_input_tokens += usage.cached_input_tokens;
                    self.log.usage.output_tokens += usage.output_tokens;
                    if !self.log.live {
                        self.log.show_plan(lines);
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
                    self.log.push_action(format!("{action}  · skipped: {why}"));
                }
                FromFlight::Say(s) => self.log.said.push(crate::model::Line::new(s)),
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
                    self.log.ending = Some(ending(&result, taken_over, &self.log));
                    done = true;
                }
            }
        }
        if hold_came {
            self.focus_cancel = true;
            self.idle_hidden = false;
            self.live_hidden = false;
            self.panel_since = ctx.input(|i| i.time);
            if !self.aero_owns_ui() {
                win::bring_to_front(self.hwnd);
            }
        }
        if done {
            if let Some(end) = self.log.ending.clone() {
                self.remember_flight(&end);
            }
            self.flight = None;
            self.hold = None;
            self.live_hidden = false;
            self.shortcut.flying.store(false, Ordering::SeqCst);
            let now = ctx.input(|i| i.time);
            self.set_panel(now, Panel::Log);
            self.load_history();
            if self.log.live && !self.aero_owns_ui() && !win::is_visible(self.hwnd) {
                self.idle_hidden = false;
                win::show_quietly(self.hwnd);
            }
        }
    }

    fn stop_flight(&mut self) {
        if let Some(f) = &self.flight {
            f.stop();
        }
        if self.demo_flying {
            self.demo_flying = false;
            self.hold = None;
            self.log.finish_current();
            self.log.ended = self.log.seconds();
            self.log.ending = Some(Ending::ok(
                "You have control. Stopped after 7 actions.",
                Some(Fix::TryAgain),
            ));
        }
    }

    fn answer(&mut self, a: HoldAnswer) {
        if let Some(h) = self.hold.take() {
            h.answer(a);
        }
        if self.demo_flying && a != HoldAnswer::Approve {
            self.stop_flight();
            return;
        }
        if a == HoldAnswer::Approve && self.log.live && !self.quiet {
            self.live_hidden = true;
            self.hide_orb();
            if let Some(aero) = &self.aero {
                aero.hide();
            }
            win::hide(self.hwnd);
            win::restore_focus(Hwnd(self.shortcut.previous.load(Ordering::SeqCst)));
        }
    }

    fn save_key(&mut self) {
        let k = self.key_input.trim().to_string();
        if k.is_empty() {
            return;
        }
        let secret = active_secret(&self.settings);
        match secret.set(&k) {
            Ok(()) => {
                self.key_note = Some((
                    format!(
                        "Saved in Windows Credential Manager · {}. Checking it…",
                        mask(&k)
                    ),
                    false,
                ));
                self.key = Some(k);
                self.key_input.clear();
                self.test_key();
            }
            Err(e) => self.key_note = Some((e.to_string(), true)),
        }
    }

    fn test_key(&mut self) {
        let slot: KeyTest = Arc::new(Mutex::new(None));
        self.key_test = Some(slot.clone());
        let prov = self.settings.provider_choice().label;
        self.key_note = Some((format!("Checking the key with {prov}…"), false));
        flight::test_key(self.key.clone(), &self.settings, move |r| {
            *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
        });
    }

    fn poll_key_test(&mut self, ctx: &egui::Context) {
        let Some(slot) = &self.key_test else { return };
        let done = slot.lock().unwrap_or_else(|e| e.into_inner()).take();
        match done {
            Some(Ok(())) => {
                let model = if self.settings.provider_choice().id == "claude" {
                    self.settings
                        .model_choice()
                        .map_or(self.settings.model.as_str(), |m| m.short)
                } else {
                    self.settings.active_model()
                };
                self.key_note = Some((format!("Works with {model}."), false));
                self.key_test = None;
            }
            Some(Err(e)) => {
                self.key_note = Some((e, true));
                self.key_test = None;
            }
            None => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
        }
    }

    fn remove_key(&mut self) {
        match active_secret(&self.settings).delete() {
            Ok(_) => {
                self.key = None;
                self.key_note =
                    Some(("Key removed from Windows Credential Manager.".into(), false));
            }
            Err(e) => self.key_note = Some((e.to_string(), true)),
        }
    }

    fn load_history(&mut self) {
        match Store::open_default().and_then(|s| s.flights(80)) {
            Ok(rows) => {
                let mut seen = std::collections::HashSet::new();
                self.recents = rows
                    .iter()
                    .filter(|r| seen.insert(r.task.to_lowercase()))
                    .map(|r| r.task.clone())
                    .take(30)
                    .collect();
                self.history.rows = rows;
                self.history.error = None;
            }
            Err(e) => self.history.error = Some(e.to_string()),
        }
    }

    fn open_flight(&mut self, id: i64) {
        if self.history.open == Some(id) {
            self.history.open = None;
            self.history.detail = None;
            return;
        }
        self.history.open = Some(id);
        if self.demo_flying || self.quiet {
            self.history.detail = demo::detail(&self.history.rows, id);
            return;
        }
        self.history.detail = Store::open_default()
            .and_then(|s| s.detail(id))
            .ok()
            .flatten();
    }

    fn clear_history(&mut self) {
        let r = if self.quiet {
            Ok(self.history.rows.len())
        } else {
            Store::open_default().and_then(|s| s.clear())
        };
        match r {
            Ok(_) => {
                self.history = History::default();
                self.recents.clear();
            }
            Err(e) => self.history.error = Some(e.to_string()),
        }
    }

    fn idle_mode(&self) -> bool {
        self.panel == Panel::None && self.hold.is_none() && !self.flying() && !self.voice.busy()
    }

    fn poll_idle_hover(&mut self, ctx: &egui::Context) {
        if !self.idle_mode() {
            self.idle_hover = false;
            self.idle_hover_until = None;
            return;
        }
        // In idle orb-only mode (not pinned), poll cursor position cheaply so hovering the
        // rosette slides the Ask bar smoothly into view without stealing keyboard focus.
        let scale = ctx.pixels_per_point();
        let orb_cx = self.orb_anchor.0 as f32;
        let orb_cy = self.orb_anchor.1 as f32 - ORB_OFFSET_ABOVE_TOP * scale;
        let hit_r = IDLE_ORB_HIT_R * scale;
        let focused = ctx.input(|i| i.focused);

        if let Some((cx, cy)) = win::cursor_pos() {
            let dx = cx as f32 - orb_cx;
            let dy = cy as f32 - orb_cy;
            let in_orb = dx * dx + dy * dy <= hit_r * hit_r;
            let in_bar = !self.idle_hidden
                && win::window_rect(self.hwnd).is_some_and(|(l, t, r, b)| {
                    let pad = (10.0 * scale).round() as i32;
                    let bridge = (28.0 * scale).round() as i32;
                    cx >= l - pad && cx <= r + pad && cy >= t - bridge && cy <= b + pad
                });
            if in_orb || (self.idle_hover && in_bar) {
                self.idle_hover_until = Some(Instant::now() + IDLE_HIDE_GRACE);
                if !self.idle_hover {
                    self.idle_hover = true;
                    if self.idle_hidden {
                        self.idle_hidden = false;
                        self.panel_since = ctx.input(|i| i.time);
                        win::show_quietly(self.hwnd);
                    }
                }
            } else if self.idle_hover {
                if focused || !self.task.trim().is_empty() {
                    self.idle_hover_until = Some(Instant::now() + IDLE_HIDE_GRACE);
                } else if self.idle_hover_until.is_none_or(|t| Instant::now() >= t) {
                    self.idle_hover = false;
                    self.idle_hover_until = None;
                    if !self.idle_pinned && !self.idle_hidden {
                        self.idle_hidden = true;
                        win::hide(self.hwnd);
                    }
                }
            }
        }
        // Keep watching softly while idle orb-only or hovering so reveal/hide feels snappy.
        if !self.idle_pinned || self.idle_hover {
            ctx.request_repaint_after(Duration::from_millis(60));
        }
    }

    /// Hides the Ask bar back into the resting idle rosette orb and returns focus to the
    /// previous window.
    fn put_away(&mut self) {
        if self.quiet {
            return;
        }
        self.idle_pinned = false;
        self.idle_hover = false;
        self.idle_hover_until = None;
        self.idle_hidden = true;
        self.aero_focused = false;
        win::hide(self.hwnd);
        win::restore_focus(Hwnd(self.shortcut.previous.load(Ordering::SeqCst)));
    }

    fn tray_commands(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.tray else { return };
        let cmds: Vec<TrayCmd> = rx.try_iter().collect();
        let now = ctx.input(|i| i.time);
        for c in cmds {
            match c {
                TrayCmd::Open => {
                    self.idle_pinned = true;
                    self.live_hidden = false;
                    if self.aero_owns_ui() {
                        self.shortcut_focus_aero = true;
                    } else {
                        self.idle_hidden = false;
                        self.focus_task = true;
                    }
                }
                TrayCmd::History => {
                    self.idle_pinned = true;
                    self.idle_hidden = false;
                    self.live_hidden = false;
                    self.load_history();
                    self.set_panel(now, Panel::History);
                    win::bring_to_front(self.hwnd);
                }
                TrayCmd::Settings => {
                    self.idle_pinned = true;
                    self.idle_hidden = false;
                    self.live_hidden = false;
                    self.set_panel(now, Panel::Settings);
                    win::bring_to_front(self.hwnd);
                }
                TrayCmd::Stop => self.stop_flight(),
            }
        }
    }

    fn hide_orb(&mut self) {
        if self.last_orb.take().is_some()
            && let Some(orb) = &self.orb
        {
            orb.update(None);
        }
    }

    fn sync_orb(&mut self, ctx: &egui::Context) {
        let Some(orb) = &self.orb else { return };
        let visible = win::is_visible(self.hwnd);
        if visible
            && !self.hide_after_first
            && let Some((l, t, r, _)) = win::window_rect(self.hwnd)
            && l > -10_000
        {
            self.orb_anchor = ((l + r) / 2, t);
        }
        // Only hide the floating rosette when a live flight is running under the full-screen
        // overlay (which paints its own orb + capsule + brackets).
        let live_hidden = self.flying() && self.log.live && !visible;
        let next = if live_hidden {
            None
        } else {
            let scale = ctx.pixels_per_point();
            let kind = if self.hold.is_some() {
                OrbKind::Hold
            } else if self.voice.listening() || self.voice.transcribing() {
                OrbKind::Listening
            } else if self.flying() {
                OrbKind::Agent
            } else if self.panel == Panel::Log
                && let Some(end) = &self.log.ending
            {
                if end.bad { OrbKind::You } else { OrbKind::Done }
            } else {
                OrbKind::Idle
            };
            let pulse_on = if reduced()
                || (!self.flying() && !self.voice.listening() && self.hold.is_none())
            {
                true
            } else {
                ((ctx.input(|i| i.time) / 0.7) as u64).is_multiple_of(2)
            };
            Some(OrbPlacement {
                kind,
                cx: self.orb_anchor.0,
                cy: self.orb_anchor.1 - (ORB_OFFSET_ABOVE_TOP * scale).round() as i32,
                scale,
                pulse_on,
                animate: !reduced(),
            })
        };
        if next != self.last_orb {
            self.last_orb = next;
            orb.update(next);
        }
    }

    /// The window border says who has control: volt while Wingmode flies, ice when listening
    /// or holding, subtle hairline when idle.
    fn update_border(&mut self) {
        let want = if self.hold.is_some() || self.voice.listening() || self.voice.transcribing() {
            rgb(ICE)
        } else if self.flying() {
            rgb(VOLT)
        } else {
            rgb(LINE)
        };
        if want != self.border {
            self.border = want;
            win::set_border(self.hwnd, want);
        }
    }
}

pub fn active_secret(settings: &Settings) -> Secret {
    if settings.provider_choice().id == "claude" {
        Secret::Claude
    } else {
        Secret::OpenAi
    }
}

pub fn env_key() -> bool {
    wingmode_models::anthropic::env_credential()
        || std::env::var("WINGMODE_BASE_URL").is_ok()
        || std::env::var("WINGMODE_API_KEY").is_ok_and(|v| !v.trim().is_empty())
}

fn rgb(c: Color32) -> [u8; 3] {
    [c.r(), c.g(), c.b()]
}

fn ending(
    result: &Result<wingmode_agent::FlightReport, String>,
    taken_over: bool,
    log: &Log,
) -> Ending {
    use wingmode_agent::Outcome::*;
    let r = match result {
        Err(e) => return friendly_error(e),
        Ok(r) => r,
    };
    let acts = match r.actions {
        1 => "1 action".to_string(),
        n => format!("{n} actions"),
    };
    let _ = log;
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
    }
}

impl eframe::App for WingmodeApp {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        SURFACE_200.to_normalized_gamma_f32()
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Some(a) = &self.aero {
            a.hide();
        }
        if let Some(orb) = &self.orb {
            orb.update(None);
        }
        if let Some(f) = &self.flight {
            f.stop();
        }
        tray::remove();
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.hide_after_first {
            if ctx.cumulative_frame_nr() >= 1 {
                win::hide(self.hwnd);
                if !self.quiet {
                    let area = win::primary_area();
                    let top_px = top_margin_px(ctx.pixels_per_point());
                    self.orb_anchor = (area.x + area.w / 2, area.y + top_px);
                    win::place_top(self.hwnd, area, top_px);
                }
                self.idle_hidden = true;
                self.hide_after_first = false;
            } else {
                ctx.request_repaint();
            }
        }
        self.drain(ctx);
        self.drain_aero(ctx);
        self.tray_commands(ctx);
        self.poll_key_test(ctx);
        self.poll_voice(ctx);
        if self.shortcut.opened.swap(false, Ordering::SeqCst) {
            self.idle_pinned = true;
            self.live_hidden = false;
            if self.aero_owns_ui() {
                self.shortcut_focus_aero = true;
                if !self.quiet {
                    win::hide(self.hwnd);
                    self.idle_hidden = true;
                }
            } else {
                self.idle_hidden = false;
                self.focus_task = true;
            }
            if self.hold.is_some() {
                self.focus_cancel = true;
            }
        } else if !self.hide_after_first
            && !self.aero_owns_ui()
            && !win::is_visible(self.hwnd)
            && !self.flying()
            && self.hold.is_none()
        {
            // Keep state in sync if the global shortcut thread tucked the window away.
            self.idle_pinned = false;
            self.idle_hidden = true;
        }
        if std::mem::take(&mut self.start_now) {
            self.start(ctx);
        }
        if self.aero.is_none() {
            self.poll_idle_hover(ctx);
        }
        // Nobody answered the hold: that is a no.
        if let Some(h) = &self.hold {
            let left = HOLD_TIMEOUT.saturating_sub(h.shown.elapsed());
            if left.is_zero() {
                self.answer(HoldAnswer::Cancel);
                self.log.said.push(crate::model::Line::new(
                    "No answer in 5 minutes, so Wingmode cancelled.",
                ));
            } else {
                ctx.request_repaint_after(std::time::Duration::from_secs(1));
            }
        }
        if self.aero_owns_ui() {
            self.sync_aero(ctx);
            if self.flying()
                || self.hold.is_some()
                || self.voice.listening()
                || self
                    .copied_at
                    .is_some_and(|t| t.elapsed().as_secs_f32() < 2.0)
            {
                ctx.request_repaint_after(Duration::from_millis(120));
            }
        } else if self.panel == Panel::Settings && self.hold.is_none() {
            if self.last_aero.take().is_some()
                && let Some(a) = &self.aero
            {
                a.hide();
            }
            self.hide_orb();
            self.update_border();
        } else {
            if self.last_aero.take().is_some()
                && let Some(a) = &self.aero
            {
                a.hide();
            }
            self.update_border();
            self.sync_orb(ctx);
        }

        // Closing the window (Alt+F4) puts it in the tray; Quit really quits.
        if ctx.input(|i| i.viewport().close_requested())
            && !self.quiet
            && !tray::QUITTING.load(Ordering::SeqCst)
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.put_away();
        }

        // Clicking away puts the bar away, unless something is going on.
        let focused = ctx.input(|i| i.focused);
        if self.was_focused
            && !focused
            && !self.flying()
            && self.hold.is_none()
            && self.panel != Panel::Welcome
            && self.key_test.is_none()
            && !self.voice.busy()
        {
            self.put_away();
        }
        self.was_focused = focused;
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let now = ctx.input(|i| i.time);
        // Esc: answer "Cancel" at a hold, stop a flight, close a panel, or put the bar away.
        if self.hold.is_none() && ctx.input(|i| i.key_pressed(Key::Escape)) {
            if self.voice.listening() {
                self.cancel_listening();
            } else if self.flying() {
                self.stop_flight();
            } else if matches!(self.panel, Panel::Settings | Panel::History | Panel::Voice) {
                self.set_panel(now, Panel::None);
            } else {
                self.set_panel(now, Panel::None);
                self.put_away();
            }
        }

        if self.panel == Panel::Settings && self.hold.is_none() {
            self.hide_orb();
            self.settings_window(ui);
            let w = settings::SETTINGS_WIDTH;
            let h = settings::SETTINGS_HEIGHT;
            if (h - self.height).abs() >= 1.0 || (w - self.width).abs() >= 1.0 {
                self.width = w;
                self.height = h;
                let ppp = ctx.pixels_per_point();
                win::resize_centered(
                    self.hwnd,
                    (w * ppp).round() as i32,
                    (h * ppp).round() as i32,
                );
            }
            return;
        }

        ui.spacing_mut().item_spacing.y = 0.0;
        let below = self.below();
        let compact = self.compact_pill();
        let want_w = if compact {
            if self.voice.listening() || self.voice.transcribing() {
                WIDTH_LISTENING
            } else {
                WIDTH_FLYING
            }
        } else if !matches!(below, Below::Nothing | Below::Recents) {
            WIDTH_PANEL
        } else {
            WIDTH
        };
        let w = ctx
            .animate_value_with_time(egui::Id::unique("window-width"), want_w, motion(0.18))
            .round();
        let min_h = if compact { PILL_HEIGHT } else { BAR_HEIGHT };
        let inner = ui.vertical(|ui| {
            ui.set_width(w);
            self.command_bar(ui);
            if below != Below::Nothing {
                self.seam(ui);
            }
            ui.spacing_mut().item_spacing.y = 7.0;
            ui.scope(|ui| {
                let age = (now - self.panel_since) as f32;
                ui.multiply_opacity(arrival(ui, age, arrive()));
                match below {
                    Below::Hold => self.review_card(ui),
                    Below::Panel(Panel::Settings) => self.settings_window(ui),
                    Below::Panel(Panel::History) => self.history_panel(ui),
                    Below::Panel(Panel::Welcome) => self.welcome(ui),
                    Below::Panel(Panel::Voice) => self.voice_panel(ui),
                    Below::Panel(_) => self.log_panel(ui),
                    Below::Recents => self.recents(ui),
                    Below::Nothing => {}
                }
            });
        });

        // Ease the window symmetrically around its horizontal center.
        let want_h = inner.response.rect.height().ceil().max(min_h);
        let h = ctx
            .animate_value_with_time(egui::Id::unique("window-height"), want_h, motion(0.16))
            .round();
        if (h - self.height).abs() >= 1.0 || (w - self.width).abs() >= 1.0 {
            self.width = w;
            self.height = h;
            let ppp = ctx.pixels_per_point();
            win::resize_centered(
                self.hwnd,
                (w * ppp).round() as i32,
                (h * ppp).round() as i32,
            );
        }
        if !self.aero_owns_ui() {
            self.sync_orb(&ctx);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Below {
    Nothing,
    Hold,
    Panel(Panel),
    Recents,
}

impl WingmodeApp {
    fn below(&self) -> Below {
        if self.hold.is_some() {
            Below::Hold
        } else if self.panel != Panel::None {
            Below::Panel(self.panel)
        } else if !self.flying() && !self.voice.busy() && !self.shown_recents().is_empty() {
            Below::Recents
        } else {
            Below::Nothing
        }
    }

    /// The line between the bar and the panel. While Wingmode flies a volt glint runs along it.
    fn seam(&self, ui: &mut egui::Ui) {
        let r = ui.available_rect_before_wrap();
        let p = ui.painter();
        let y = r.top();
        if self.hold.is_some() {
            p.hline(r.x_range(), y, Stroke::new(1.0, ICE));
        } else if self.flying() && reduced() {
            p.hline(r.x_range(), y, Stroke::new(1.0, VOLT));
        } else if self.flying() {
            p.hline(r.x_range(), y, Stroke::new(1.0, alpha(VOLT, 0.55)));
            let t = (ui.input(|i| i.time) as f32 / 1.6).fract();
            let x = r.left() - 120.0 + (r.width() + 240.0) * ease_out(t);
            for i in 0..12 {
                let w = 120.0 * (1.0 - i as f32 / 12.0);
                let seg = (x - w).max(r.left())..=(x + w).min(r.right());
                if seg.start() < seg.end() {
                    p.hline(seg, y, Stroke::new(1.0, alpha(VOLT, 0.12)));
                }
            }
            ui.ctx().request_repaint();
        } else {
            p.hline(r.x_range(), y, Stroke::new(1.0, LINE));
        }
    }
}
