//! Voice: speak a task instead of typing it. Parakeet runs on this computer; no audio leaves it.
//!
//! Click the microphone (or Ctrl M) and speak. When `voice_send` is on, stopping sends the
//! task straight away; otherwise the words wait in the task field. Voice can never answer a hold.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use eframe::egui::{self, Align, Align2, Color32, CornerRadius, Layout, Pos2, Rect, Stroke, vec2};
use wingmode_voice::endpoint::State;
use wingmode_voice::{Parakeet, Recorder, Transcript, model};

use super::{Panel, WingmodeApp};
use crate::style::*;
use crate::widgets::*;

/// Bars in the waveform.
const BARS: usize = 56;

type Slot<T> = Arc<Mutex<Option<Result<T, String>>>>;

struct Install {
    done: Arc<AtomicU64>,
    total: Arc<AtomicU64>,
    cancel: Arc<AtomicBool>,
    result: Slot<PathBuf>,
}

#[derive(Default)]
pub(super) struct Voice {
    engine: Arc<OnceLock<Result<Parakeet, String>>>,
    loading: bool,
    rec: Option<Recorder>,
    /// Pretend to listen (`--demo voice`).
    demo_listening: bool,
    started: f64,
    levels: VecDeque<f32>,
    last_level: f64,
    work: Option<Slot<Transcript>>,
    /// Fly the words as soon as they are written down (the person stopped talking).
    send_after: bool,
    install: Option<Install>,
    error: Option<String>,
    /// A short word in the empty task field, e.g. after nothing was heard, until this time.
    pub hint: Option<(String, f64)>,
    pub ready_note: bool,
}

impl Voice {
    pub fn listening(&self) -> bool {
        self.rec.is_some() || self.demo_listening
    }
    pub fn transcribing(&self) -> bool {
        self.work.is_some()
    }
    pub fn level(&self) -> f32 {
        self.levels.back().copied().unwrap_or(0.65).clamp(0.15, 1.0)
    }
    /// Something is going on that clicking away should not interrupt.
    pub fn busy(&self) -> bool {
        self.listening() || self.transcribing() || self.install.is_some()
    }
}

impl WingmodeApp {
    /// The microphone button: click to speak, click again to stop.
    pub(super) fn mic_button(&mut self, ui: &mut egui::Ui) {
        let listening = self.voice.listening();
        let tip = if listening {
            "Stop and write it down (Enter)"
        } else {
            "Speak a task (Ctrl M)"
        };
        let t = ui
            .ctx()
            .animate_bool_with_time(egui::Id::unique("mic-on"), listening, quick());
        let resp = icon_button(ui, self.panel == Panel::Voice, tip, |p, r, ink, _| {
            draw_mic(p, r, lerp_color(ink, ICE, t));
        });
        if resp.clicked() {
            let ctx = ui.ctx().clone();
            self.toggle_voice(&ctx);
        }
    }

    pub(super) fn toggle_voice(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        if self.flying() || self.voice.transcribing() {
            return;
        }
        if self.voice.demo_listening {
            self.voice.demo_listening = false;
            return;
        }
        if self.voice.listening() {
            // A click or Enter mid-sentence: same as stopping to talk.
            self.finish_listening(ctx, self.settings.voice_send);
            return;
        }
        let Some(dir) = model::installed() else {
            self.set_panel(now, Panel::Voice);
            return;
        };
        self.voice.error = None;
        self.voice.hint = None;
        if !self.voice.loading {
            // Load the model while the person speaks; it takes a second or two.
            self.voice.loading = true;
            let engine = self.voice.engine.clone();
            std::thread::spawn(move || {
                let _ = engine.set(Parakeet::load(&dir).map_err(|e| e.to_string()));
            });
        }
        match Recorder::start() {
            Ok(rec) => {
                self.voice.rec = Some(rec);
                self.voice.started = now;
                self.voice.levels.clear();
                if self.panel == Panel::Voice {
                    self.set_panel(now, Panel::None);
                }
            }
            Err(e) => {
                self.voice.error = Some(e.to_string());
                self.set_panel(now, Panel::Voice);
            }
        }
    }

    /// Throw the recording away (Esc).
    pub(super) fn cancel_listening(&mut self) {
        self.voice.rec = None;
        self.voice.demo_listening = false;
    }

    fn finish_listening(&mut self, ctx: &egui::Context, send: bool) {
        let Some(rec) = self.voice.rec.take() else {
            return;
        };
        self.voice.send_after = send;
        let audio = rec.stop();
        let slot: Slot<Transcript> = Arc::default();
        self.voice.work = Some(slot.clone());
        let engine = self.voice.engine.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let mut waited = Duration::ZERO;
            let result = loop {
                if let Some(e) = engine.get() {
                    break match e {
                        Ok(p) => Ok(p.transcribe(audio.rate, &audio.samples)),
                        Err(e) => Err(e.clone()),
                    };
                }
                if waited > Duration::from_secs(60) {
                    break Err("The voice model took too long to load.".into());
                }
                std::thread::sleep(Duration::from_millis(15));
                waited += Duration::from_millis(15);
            };
            *slot.lock().unwrap_or_else(|p| p.into_inner()) = Some(result);
            ctx.request_repaint();
        });
    }

    /// Called every frame: levels, finished transcriptions and downloads.
    pub(super) fn poll_voice(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        if let Some(rec) = &self.voice.rec {
            if now - self.voice.last_level >= 0.045 {
                self.voice.last_level = now;
                push_level(&mut self.voice.levels, rec.level());
            }
            let state = rec.state();
            if state == State::Nothing {
                self.voice.rec = None;
                self.voice.hint = Some((
                    "Nothing heard. Try again, a little closer".into(),
                    now + 4.0,
                ));
                self.focus_task = true;
            } else if state == State::Ended && self.settings.voice_send {
                self.finish_listening(ctx, true);
            } else if rec.elapsed() >= wingmode_voice::capture::MAX {
                self.finish_listening(ctx, self.settings.voice_send);
            }
            ctx.request_repaint_after(Duration::from_millis(30));
        } else if self.voice.demo_listening {
            if now - self.voice.last_level >= 0.045 {
                self.voice.last_level = now;
                let t = now as f32;
                let speech = (0.5 + 0.5 * (t * 2.3).sin()) * (0.6 + 0.4 * (t * 7.1).sin().abs());
                push_level(&mut self.voice.levels, speech.clamp(0.05, 1.0));
            }
            ctx.request_repaint_after(Duration::from_millis(30));
        }

        let done = self
            .voice
            .work
            .as_ref()
            .and_then(|w| w.lock().ok().and_then(|mut g| g.take()));
        if let Some(result) = done {
            self.voice.work = None;
            match result {
                Ok(t) if t.text.is_empty() => {
                    self.voice.hint = Some((
                        "Nothing heard. Try again, a little closer".into(),
                        now + 4.0,
                    ));
                }
                Ok(t) => {
                    tracing::info!(
                        "voice: {:.1} s of audio in {} ms",
                        t.audio.as_secs_f64(),
                        t.took.as_millis()
                    );
                    let before = self.task.trim_end();
                    self.task = if before.is_empty() {
                        t.text
                    } else {
                        format!("{before} {}", t.text)
                    };
                    self.typed = self.task.clone();
                    self.recall = None;
                    if std::mem::take(&mut self.voice.send_after) && self.hold.is_none() {
                        self.start(ctx);
                    }
                }
                Err(e) => {
                    self.voice.error = Some(e);
                    self.set_panel(now, Panel::Voice);
                }
            }
            self.focus_task = true;
        }

        let installed = self
            .voice
            .install
            .as_ref()
            .and_then(|i| i.result.lock().ok().and_then(|mut g| g.take()));
        if let Some(result) = installed {
            self.voice.install = None;
            match result {
                Ok(_) => self.voice.ready_note = true,
                Err(e) => self.voice.error = Some(e),
            }
        }
        if self.voice.install.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn start_install(&mut self, ctx: &egui::Context) {
        let i = Install {
            done: Arc::default(),
            total: Arc::new(AtomicU64::new(model::BYTES)),
            cancel: Arc::default(),
            result: Arc::default(),
        };
        let (done, total, cancel, result) = (
            i.done.clone(),
            i.total.clone(),
            i.cancel.clone(),
            i.result.clone(),
        );
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let r = model::install(
                |d, t| {
                    done.store(d, Ordering::Relaxed);
                    total.store(t, Ordering::Relaxed);
                },
                &cancel,
            )
            .map_err(|e| e.to_string());
            *result.lock().unwrap_or_else(|p| p.into_inner()) = Some(r);
            ctx.request_repaint();
        });
        self.voice.error = None;
        self.voice.install = Some(i);
    }

    /// Compact 12-bar live waveform for the floating Listening capsule.
    pub(super) fn mini_waveform(&self, ui: &mut egui::Ui, width: f32) {
        let (rect, _) = ui.allocate_exact_size(vec2(width, 20.0), egui::Sense::hover());
        let p = ui.painter();
        let now = ui.input(|i| i.time) as f32;
        let y = rect.center().y;
        const MINI: usize = 12;
        let step = rect.width() / MINI as f32;
        let n = self.voice.levels.len();
        for i in 0..MINI {
            let raw = if i + n >= MINI {
                self.voice.levels[i + n - MINI]
            } else {
                0.0
            };
            let idle = if reduced() {
                0.22
            } else {
                0.16 + 0.10 * (now * 4.5 + i as f32 * 0.65).sin().abs()
            };
            let level = raw.max(idle);
            let h = 3.0 + level * 14.0;
            let x = rect.left() + step * (i as f32 + 0.5);
            let fade = 0.40 + 0.60 * (i as f32 / (MINI - 1) as f32);
            p.line_segment(
                [Pos2::new(x, y - h / 2.0), Pos2::new(x, y + h / 2.0)],
                Stroke::new((step * 0.48).clamp(1.6, 2.4), alpha(ICE, fade)),
            );
        }
    }

    /// Where the task field was: what the microphone hears, then "Writing it down".
    pub(super) fn voice_strip(&mut self, ui: &mut egui::Ui) {
        let (rect, _) =
            ui.allocate_exact_size(vec2(ui.available_width(), 28.0), egui::Sense::hover());
        let p = ui.painter();
        let now = ui.input(|i| i.time);
        let y = rect.center().y;
        if self.voice.transcribing() {
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(rect)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            spinner(&mut child, ICE);
            child.add_space(8.0);
            child.label(
                egui::RichText::new("Writing it down")
                    .font(sans(15.0))
                    .color(INK_MUTED),
            );
            return;
        }
        // A breathing ice dot: the microphone is open.
        let breath = if reduced() {
            1.0
        } else {
            0.65 + 0.35 * (now as f32 * std::f32::consts::TAU / 1.2).cos()
        };
        let dot = Pos2::new(rect.left() + 5.0, y);
        p.circle_filled(dot, 7.0, alpha(ICE, 0.18 * breath));
        p.circle_filled(dot, 4.0, ICE);
        let label = p.text(
            Pos2::new(rect.left() + 18.0, y),
            Align2::LEFT_CENTER,
            "Listening",
            sans(15.0),
            INK,
        );
        let secs = (now - self.voice.started).max(0.0) as u64;
        let clock = p.text(
            Pos2::new(rect.right(), y),
            Align2::RIGHT_CENTER,
            format!("{}:{:02}", secs / 60, secs % 60),
            mono(12.0),
            INK_MUTED,
        );
        // The waveform, newest on the right, fading into the past.
        let left = label.right() + 14.0;
        let right = clock.left() - 12.0;
        if right <= left {
            return;
        }
        let step = (right - left) / BARS as f32;
        let n = self.voice.levels.len();
        for i in 0..BARS {
            let level = if i + n >= BARS {
                self.voice.levels[i + n - BARS]
            } else {
                0.0
            };
            let h = 2.0 + level * 20.0;
            let x = left + step * (i as f32 + 0.5);
            let fade = 0.25 + 0.75 * (i as f32 / BARS as f32);
            p.line_segment(
                [Pos2::new(x, y - h / 2.0), Pos2::new(x, y + h / 2.0)],
                Stroke::new((step * 0.5).clamp(1.5, 3.0), alpha(ICE, fade)),
            );
        }
    }

    /// The voice panel: get the model, watch it download, or see what went wrong.
    pub(super) fn voice_panel(&mut self, ui: &mut egui::Ui) {
        let now = ui.input(|i| i.time);
        let ctx = ui.ctx().clone();
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                heading(ui, "Voice");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if icon_button(ui, false, "Close (Esc)", draw_close).clicked() {
                        self.set_panel(now, Panel::None);
                        self.focus_task = true;
                    }
                });
            });
            ui.add_space(8.0);
            if let Some(i) = &self.voice.install {
                let done = i.done.load(Ordering::Relaxed);
                let total = i.total.load(Ordering::Relaxed).max(1);
                body(ui, "Downloading Parakeet. It runs on this computer, so your voice never leaves it.");
                ui.add_space(12.0);
                progress(ui, done as f32 / total as f32);
                ui.add_space(8.0);
                let cancel = i.cancel.clone();
                ui.horizontal(|ui| {
                    let mb = |b: u64| b as f64 / 1_048_576.0;
                    readout(
                        ui,
                        &format!(
                            "{:.0} / {:.0} MB · {:.0}%",
                            mb(done),
                            mb(total),
                            done as f64 * 100.0 / total as f64
                        ),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if small_button(ui, "Cancel", ButtonStyle::Secondary).clicked() {
                            cancel.store(true, Ordering::Relaxed);
                        }
                    });
                });
            } else if model::installed().is_some() || self.voice.ready_note {
                body(ui, "Voice is ready. Click the microphone or press Ctrl M, speak, then press Enter. The words land here for you to check before anything flies.");
                if let Some(e) = &self.voice.error {
                    ui.add_space(8.0);
                    note(ui, e, true);
                }
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if button(ui, "Speak now", ButtonStyle::Primary).clicked() {
                        self.voice.ready_note = false;
                        self.toggle_voice(&ctx);
                    }
                });
            } else {
                body(ui, "Speak your task instead of typing it. Wingmode uses Parakeet, NVIDIA's speech model, right on this computer: your voice never leaves it.");
                ui.add_space(6.0);
                readout(ui, "One download, 466 MB · Polish, English and 23 more languages");
                if let Some(e) = &self.voice.error {
                    ui.add_space(8.0);
                    note(ui, e, true);
                }
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if button(ui, "Download", ButtonStyle::Primary).clicked() {
                        self.start_install(&ctx);
                    }
                    ui.add_space(4.0);
                    if button(ui, "Not now", ButtonStyle::Ghost).clicked() {
                        self.set_panel(now, Panel::None);
                        self.focus_task = true;
                    }
                });
            }
        });
    }

    /// `--demo voice`, `voice-get`, `voice-download`.
    pub(super) fn demo_voice(&mut self, which: &str) {
        self.task.clear();
        self.typed.clear();
        match which {
            "voice" => {
                self.panel = Panel::None;
                self.voice.demo_listening = true;
                for i in 0..BARS {
                    let t = i as f32 * 0.045;
                    let s = (0.5 + 0.5 * (t * 2.3).sin()) * (0.6 + 0.4 * (t * 7.1).sin().abs());
                    push_level(&mut self.voice.levels, s.clamp(0.05, 1.0));
                }
            }
            "voice-download" => {
                self.panel = Panel::Voice;
                self.voice.install = Some(Install {
                    done: Arc::new(AtomicU64::new(model::BYTES * 37 / 100)),
                    total: Arc::new(AtomicU64::new(model::BYTES)),
                    cancel: Arc::default(),
                    result: Arc::default(),
                });
            }
            _ => self.panel = Panel::Voice,
        }
    }
}

fn push_level(levels: &mut VecDeque<f32>, level: f32) {
    // A little smoothing so the bars move like a voice, not like noise.
    let prev = levels.back().copied().unwrap_or(0.0);
    levels.push_back(prev * 0.35 + level * 0.65);
    while levels.len() > BARS {
        levels.pop_front();
    }
}

/// A thin progress rail, ice on the track.
fn progress(ui: &mut egui::Ui, frac: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), egui::Sense::hover());
    let shown = ui.ctx().animate_value_with_time(
        egui::Id::unique("voice-progress"),
        frac.clamp(0.0, 1.0),
        motion(0.25),
    );
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(3), SURFACE_300);
    let mut fill = rect;
    fill.set_width((rect.width() * shown).max(6.0));
    p.rect_filled(fill, CornerRadius::same(3), ICE);
}

/// A microphone: capsule, cradle and stem.
pub fn draw_mic(p: &egui::Painter, rect: Rect, ink: Color32) {
    let c = rect.center() + vec2(0.0, -1.5);
    let stroke = Stroke::new(1.5, ink);
    let capsule = Rect::from_center_size(c + vec2(0.0, -1.5), vec2(6.0, 10.0));
    p.rect_stroke(
        capsule,
        CornerRadius::same(3),
        stroke,
        egui::StrokeKind::Middle,
    );
    let pts: Vec<Pos2> = (0..=16)
        .map(|i| {
            let a = std::f32::consts::PI * i as f32 / 16.0;
            c + vec2(-a.cos() * 5.5, a.sin() * 5.0)
        })
        .collect();
    p.add(egui::Shape::line(pts, stroke));
    p.line_segment([c + vec2(0.0, 5.0), c + vec2(0.0, 8.0)], stroke);
    p.line_segment([c + vec2(-3.0, 8.0), c + vec2(3.0, 8.0)], stroke);
}
