//! The app. The Island at the top of the screen is where flights happen; one window holds the
//! past flights, the settings and the first-run welcome.
//!
//! This file has the state and the loop. What the person sees and can do is in the modules below.

mod demo;
mod flights;
mod flying;
mod idle;
mod island;
mod launch;
mod service;
mod settings;
mod typing;
mod voice;
mod welcome;
mod window;

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant, SystemTime};

use egui::Color32;
use wingmode_config::Settings;
use wingmode_mcp::client::Toolbox;
use wingmode_models::Setup;
use wingmode_overlay::{AeroState, AeroSurface, Overlay};

use self::flights::Flights;
use self::service::written_at;
use self::welcome::Welcome;
use self::window::Window;
use crate::flight::{FlightHandle, HOLD_TIMEOUT, HoldAnswer, HoldRequest};
use crate::model::Log;
use crate::shell::{App, Start};
use crate::shortcut::Keys;
use crate::style::*;
use crate::tray::{self, TrayCmd};
use crate::widgets::*;
use crate::win::{self, Hwnd, Screen, Shortcut};
use crate::work::Pending;

pub use self::launch::Launch;
pub use self::window::SIZE;

pub struct WingmodeApp {
    ctx: egui::Context,
    shortcut: Arc<Shortcut>,
    /// The brackets around the screen while a flight is live.
    overlay: Option<Arc<Overlay>>,
    tray: Option<Receiver<TrayCmd>>,
    /// Where Wingmode is: the primary monitor, or another one in a demo.
    screen: Screen,
    settings: Settings,
    /// When the settings file was last written, as far as this window knows: the command line
    /// may change it too.
    settings_at: Option<SystemTime>,
    /// The service, model and key the settings lead to.
    setup: wingmode_core::Result<Setup>,
    /// The person's MCP servers, running from the first one they add.
    toolbox: Option<Arc<Toolbox>>,
    /// Claude without a stored key: whether `ant auth login` stands in, once known.
    signed_in: Option<bool>,
    signing: Option<Pending<wingmode_core::Result<()>>>,

    /// The task being typed.
    task: String,
    /// What the person typed, before ↑ ↓ put a recent task in the field.
    typed: String,
    recall: Option<usize>,
    recents: Vec<String>,
    /// The Island shows its typing field (the keyboard was chosen over the voice).
    typing: bool,
    /// The caret in it.
    line: typing::Typing,

    flight: Option<FlightHandle>,
    hold: Option<HoldRequest>,
    log: Log,
    /// The last flight's result is on the Island.
    card: bool,
    /// When it, or the hold, came up (egui time).
    card_since: f64,
    /// Every action of the flight is listed under its result.
    show_trace: bool,
    copied_at: Option<Instant>,
    /// Flights of this session, summed up for follow-ups ("now send that list to Fez").
    earlier: Vec<(String, Instant)>,
    /// Flights see and touch only this app, until the person says otherwise or Wingmode ends.
    stay_in: Option<String>,
    start_now: bool,

    island: AeroSurface,
    /// What it shows.
    shown: Option<AeroState>,
    /// A few words on it, for a moment.
    notice: Option<island::Notice>,
    /// It has the keyboard.
    island_keys: bool,
    /// It should take it.
    take_keys: bool,
    /// The pointer is over it.
    hovered: bool,

    /// What the window is open for.
    window: Option<Window>,
    window_since: f64,
    hwnd: Hwnd,
    /// A field had the keyboard in the last frame.
    had_field: bool,
    flights: Flights,
    page: settings::Page,
    welcome: Welcome,
    key_input: String,
    key_note: Option<(String, bool)>,
    /// A key test running on another thread.
    key_test: Option<Pending<wingmode_core::Result<String>>>,
    starts_with_windows: bool,

    voice: voice::Voice,
    speech: crate::speak::Speech,
    /// The next flight was asked for by voice…
    next_from_voice: bool,
    /// …and this one was: its hold and its result are said out loud.
    voice_flight: bool,
    spoken: Option<island::Spoken>,
    /// Listen once Wingmode stops talking: for a "no" at a hold, or a follow-up.
    listen_after: Option<voice::Purpose>,

    /// Beside the person's work: no focus, no shortcut, no tray.
    quiet: bool,
    /// Started with `--demo`: nothing is saved.
    demo: bool,
    /// A `--demo` flight that pretends to be in the air.
    demo_flying: bool,
    /// Started with `--preview`.
    preview_only: bool,
    /// The person has been told that another app owns the shortcut.
    told_keys: bool,
    /// Tracks Escape edge so listening or speech can stop even without Island focus.
    esc_down: bool,
    /// The first pass of [`App::logic`] is over.
    started: bool,
}

impl WingmodeApp {
    pub fn new(start: &Start, launch: Launch) -> Self {
        let ctx = start.ctx;
        let hwnd = start.hwnd;
        crate::style::install(ctx);
        if let Some(z) = launch.zoom {
            ctx.set_zoom_factor(z.clamp(0.5, 4.0));
        }
        win::exclude_from_capture(hwnd);
        win::style_window(hwnd, rgb(LINE_STRONG));
        let monitors = wingmode_capture::monitors().unwrap_or_else(|e| {
            tracing::warn!("listing monitors: {e}");
            Vec::new()
        });
        let mut settings = Settings::load();
        let settings_at = written_at();
        if launch.preview {
            settings.live = false;
        }

        let wake = ctx.clone();
        let island = match AeroSurface::start(move || wake.request_repaint()) {
            Ok(i) => i,
            Err(e) => {
                tracing::error!("the Island: {e}");
                win::alert(
                    "Wingmode could not open its Island, so it has nowhere to show itself. Restart Windows and try again.",
                );
                std::process::exit(1);
            }
        };

        let shortcut = Arc::new(Shortcut::new(Keys::from_settings(&settings.shortcut)));
        let quiet = launch.quiet();
        let mut screen = win::primary();
        let mut tray_rx = None;
        if quiet {
            // A demo or test run stays off the main screen.
            let other = match launch.monitor {
                Some(n) => monitors.get(n),
                None => monitors.iter().find(|m| !m.primary),
            };
            if let Some(m) = other {
                screen = Screen {
                    area: m.bounds,
                    scale: m.scale,
                };
            }
        } else {
            let wake = ctx.clone();
            win::spawn_shortcut(shortcut.clone(), move || wake.request_repaint());
            let wake = ctx.clone();
            tray_rx = Some(tray::spawn(
                hwnd,
                shortcut.clone(),
                wingmode_overlay::mark::to_rgba(&wingmode_overlay::mark::app_icon(32)),
                32,
                move || wake.request_repaint(),
            ));
        }
        let overlay = if launch.demo.is_none() {
            Overlay::start(screen.area, screen.scale).ok().map(Arc::new)
        } else {
            None
        };

        let setup = Setup::new(&settings);
        let first_run = !settings.onboarded && launch.task.is_none() && !launch.background;
        let mut app = Self {
            ctx: ctx.clone(),
            shortcut,
            overlay,
            tray: tray_rx,
            screen,
            settings,
            settings_at,
            setup,
            toolbox: None,
            signed_in: None,
            signing: None,
            task: String::new(),
            typed: String::new(),
            recall: None,
            recents: Vec::new(),
            typing: false,
            line: typing::Typing::default(),
            flight: None,
            hold: None,
            log: Log::default(),
            card: false,
            card_since: 0.0,
            show_trace: false,
            copied_at: None,
            earlier: Vec::new(),
            stay_in: None,
            start_now: launch.task.is_some(),
            island,
            shown: None,
            notice: None,
            island_keys: false,
            take_keys: false,
            hovered: false,
            window: first_run.then_some(Window::Welcome),
            window_since: 0.0,
            hwnd,
            had_field: false,
            flights: Flights::default(),
            page: settings::Page::default(),
            welcome: Welcome::default(),
            key_input: String::new(),
            key_note: None,
            key_test: None,
            starts_with_windows: tray::autostart(),
            voice: voice::Voice::default(),
            speech: crate::speak::Speech::start(),
            next_from_voice: false,
            voice_flight: false,
            spoken: None,
            listen_after: None,
            quiet,
            demo: launch.demo.is_some(),
            demo_flying: false,
            preview_only: launch.preview,
            told_keys: false,
            esc_down: false,
            started: false,
        };
        if launch.demo.is_none() {
            app.speech.set_bangla_style(app.settings.bangla_voice_style);
            app.load_flights();
            app.check_sign_in(ctx);
            app.follow_tools();
            // The first "open Spotify" should not wait for the list of apps.
            std::thread::spawn(wingmode_input::win::launch::warm_up);
        }
        if let Some(t) = launch.task {
            app.task = t;
        }
        if let Some(d) = launch.demo {
            app.demo(&d);
        }
        app
    }

    /// Hands the keyboard back to the app the person was in, if the Island has it.
    fn let_go_of_keys(&mut self) {
        if std::mem::take(&mut self.island_keys) {
            self.shortcut.give_back_focus();
        }
    }

    /// The person can move Wingmode's home: another primary monitor, resolution or scale.
    fn follow_screen(&mut self) {
        if self.quiet {
            return;
        }
        let now = win::primary();
        if now != self.screen {
            self.screen = now;
            if let Some(o) = &self.overlay {
                o.set_monitor(now.area, now.scale);
            }
        }
    }

    /// Moves as much as the person wants: as Windows says, unless the settings say otherwise.
    fn follow_motion(&self) {
        set_reduced(match self.settings.animations.as_str() {
            "on" => false,
            "off" => true,
            _ => !wingmode_overlay::animations_enabled(),
        });
    }

    /// Nobody answered the hold: that is a no.
    fn time_out_hold(&mut self, ctx: &egui::Context) {
        let Some(h) = &self.hold else { return };
        if h.shown.elapsed() < HOLD_TIMEOUT {
            ctx.request_repaint_after(Duration::from_secs(1));
            return;
        }
        self.answer(HoldAnswer::Cancel);
        self.log.why = Some("There was no answer for 5 minutes.".into());
    }
}

fn rgb(c: Color32) -> [u8; 3] {
    [c.r(), c.g(), c.b()]
}

impl App for WingmodeApp {
    fn background(&self) -> Color32 {
        SURFACE_200
    }

    fn on_exit(&mut self) {
        self.island.hide();
        if let Some(f) = &self.flight {
            f.stop();
        }
        tray::remove();
    }

    fn logic(&mut self, ctx: &egui::Context) {
        let first = !std::mem::replace(&mut self.started, true);
        if first && self.window.is_some() {
            self.present_window();
        }
        self.follow_screen();
        self.follow_motion();
        self.drain(ctx);
        self.island_events(ctx);
        self.tray_commands(ctx);
        self.poll_key_test();
        self.poll_sign_in();
        self.poll_voice(ctx);
        // Escape stops listening, transcribing, speaking, a hold, or a preview flight even when
        // the Island lacks keyboard focus. Live flights use Handover's double-Esc instead.
        let preview_fly = self.flying() && !self.log.live;
        if self.voice.busy() || self.speech.speaking() || self.hold.is_some() || preview_fly {
            let down = win::esc_down();
            if down && !self.esc_down {
                if self.voice.busy() {
                    self.cancel_listening();
                } else if self.hold.is_some() {
                    self.answer(HoldAnswer::Cancel);
                } else if preview_fly {
                    self.stop_flight();
                } else if self.speech.speaking() {
                    self.speech.stop();
                }
            }
            self.esc_down = down;
            ctx.request_repaint_after(Duration::from_millis(35));
        } else {
            self.esc_down = win::esc_down();
        }
        if self.shortcut.talk.swap(false, Ordering::SeqCst) {
            self.talk_down(ctx);
        }
        if self.shortcut.released.swap(false, Ordering::SeqCst) {
            let held = f64::from(self.shortcut.held_ms.load(Ordering::SeqCst)) / 1000.0;
            self.talk_up(ctx, Some(held));
        }
        self.converse(ctx);
        self.tell_keys_taken();
        if std::mem::take(&mut self.start_now) {
            self.start(ctx);
        }
        self.time_out_hold(ctx);
        self.show_island(ctx);

        // Closing the window (Alt+F4) leaves Wingmode running; Quit really quits.
        if ctx.input(|i| i.viewport().close_requested())
            && !self.quiet
            && !tray::QUITTING.load(Ordering::SeqCst)
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.close_window();
        }
        // `wingmode bench app` waits for this word.
        if first && std::env::var_os("WINGMODE_SAY_READY").is_some() {
            println!("ready");
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui) {
        self.window_ui(ui);
    }
}
