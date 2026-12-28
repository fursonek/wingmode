//! Voice in Settings: getting the speech models, and picking a voice.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use egui::{Align, CornerRadius, Layout, vec2};
use wingmode_voice::model;

use super::{BARS, Install, push_level};
use crate::app::WingmodeApp;
use crate::app::settings::Tab;
use crate::app::window::Window;
use crate::style::*;
use crate::widgets::*;

impl WingmodeApp {
    pub(super) fn start_install(&mut self, ctx: &egui::Context) {
        self.voice.error = None;
        self.voice.install = Some(install(ctx, model::PARAKEET));
    }

    /// Speech to text is ready to use.
    pub(in crate::app) fn hears(&self) -> bool {
        self.voice.install.is_none() && model::installed().is_some()
    }

    /// Speech to text in Settings: download it, or say that it is there.
    pub(in crate::app) fn hearing_row(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        if let Some(i) = &self.voice.install {
            download_row(ui, i);
            return;
        }
        ui.horizontal(|ui| {
            if model::installed().is_some() {
                note(ui, "Ready · 25 languages", false);
                if self.window == Some(Window::Welcome) {
                    return;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_space(-BUTTON_PAD);
                    if small_button(ui, "Remove", ButtonStyle::Ghost)
                        .on_hover_text("Delete the speech model from this PC (it takes 640 MB)")
                        .clicked()
                        && !self.demo
                    {
                        // The engine may have it open; it is loaded again when it comes back.
                        self.forget_engine();
                        self.voice.error = model::uninstall().err().map(|e| e.to_string());
                    }
                });
            } else {
                note(
                    ui,
                    "Not downloaded · 466 MB · English, Polish and 23 more",
                    false,
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if small_button(ui, "Download", ButtonStyle::Primary).clicked() {
                        self.start_install(&ctx);
                    }
                });
            }
        });
        if let Some(e) = &self.voice.error {
            ui.add_space(6.0);
            note(ui, e, true);
        }
    }

    /// Lets go of the speech engine, so the next recording loads it afresh.
    pub(super) fn forget_engine(&mut self) {
        self.voice.engine = Arc::default();
        self.voice.loading = false;
    }

    /// The natural voice in Settings: download it, pick one of its ten voices, hear it.
    pub(in crate::app) fn natural_voice_row(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        if let Some(i) = &self.voice.speech_install {
            download_row(ui, i);
            return;
        }
        if model::pack_installed(&model::VOICE).is_none() {
            ui.horizontal(|ui| {
                note(
                    ui,
                    "Not downloaded · 129 MB · English, Polish and 29 more",
                    false,
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if small_button(ui, "Download", ButtonStyle::Primary).clicked() {
                        self.voice.speech_error = None;
                        self.voice.speech_install = Some(install(&ctx, model::VOICE));
                    }
                });
            });
        } else {
            ui.horizontal(|ui| {
                let n = self.settings.voice_speaker.clamp(0, SPEAKERS - 1);
                let back = small_button(ui, "‹", ButtonStyle::Secondary);
                name_it(&back, egui::Role::Button, "Voice before");
                if back.clicked() {
                    self.settings.voice_speaker = (n + SPEAKERS - 1) % SPEAKERS;
                    self.save_settings();
                    self.preview_voice();
                }
                note(ui, &format!("Voice {} of {SPEAKERS}", n + 1), false);
                let next = small_button(ui, "›", ButtonStyle::Secondary);
                name_it(&next, egui::Role::Button, "Next voice");
                if next.clicked() {
                    self.settings.voice_speaker = (n + 1) % SPEAKERS;
                    self.save_settings();
                    self.preview_voice();
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_space(-BUTTON_PAD);
                    let playing = self.speech.speaking();
                    let label = if playing { "Stop" } else { "Listen" };
                    if small_button(ui, label, ButtonStyle::Ghost).clicked() {
                        if playing {
                            self.speech.stop();
                        } else {
                            self.preview_voice();
                        }
                    }
                });
            });
            if self.speech.speaking() {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        }
        if let Some(e) = &self.voice.speech_error {
            ui.add_space(6.0);
            note(ui, e, true);
        }
    }

    fn preview_voice(&mut self) {
        self.speech.say(
            "Done. Your shopping list is on the desktop. Gotowe, lista jest na pulpicie.",
            self.settings.voice_speaker,
        );
    }

    /// `--demo voice`, `voice-get`, `voice-download`.
    pub(in crate::app) fn demo_voice(&mut self, which: &str) {
        self.task.clear();
        self.typed.clear();
        match which {
            "voice" => {
                self.voice.demo_listening = true;
                self.voice.partial = "Write a shopping list for pancakes".into();
                for i in 0..BARS {
                    let t = i as f32 * 0.045;
                    let s = (0.5 + 0.5 * (t * 2.3).sin()) * (0.6 + 0.4 * (t * 7.1).sin().abs());
                    push_level(&mut self.voice.levels, s.clamp(0.05, 1.0));
                }
            }
            "voice-download" => {
                self.demo_page(Tab::Voice);
                self.voice.install = Some(Install {
                    done: Arc::new(AtomicU64::new(model::BYTES * 37 / 100)),
                    total: Arc::new(AtomicU64::new(model::BYTES)),
                    cancel: Arc::default(),
                    result: Arc::default(),
                });
            }
            _ => self.demo_page(Tab::Voice),
        }
    }
}

/// Voices built into the natural voice model.
const SPEAKERS: i32 = 10;

/// How far a download is, with a way to stop it.
fn download_row(ui: &mut egui::Ui, i: &Install) {
    let done = i.done.load(Ordering::Relaxed);
    let total = i.total.load(Ordering::Relaxed).max(1);
    progress(ui, done as f32 / total as f32);
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let mb = |b: u64| b as f64 / 1_048_576.0;
        note(ui, &format!("{:.0} / {:.0} MB", mb(done), mb(total)), false);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if small_button(ui, "Cancel", ButtonStyle::Secondary).clicked() {
                i.cancel.store(true, Ordering::Relaxed);
            }
        });
    });
}

/// Downloads `pack` on its own thread.
fn install(ctx: &egui::Context, pack: model::Pack) -> Install {
    let i = Install {
        done: Arc::default(),
        total: Arc::new(AtomicU64::new(pack.bytes)),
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
        crate::win::lower_this_thread();
        let mut last_paint = Instant::now() - Duration::from_millis(200);
        let r = model::install_pack(
            &pack,
            |d, t| {
                done.store(d, Ordering::Relaxed);
                total.store(t, Ordering::Relaxed);
                // Wake the window only when the bytes actually moved, and no more than a few
                // times a second: the old fixed 10 Hz poll re-rendered the whole page even when
                // the download was done.
                if last_paint.elapsed() >= Duration::from_millis(150) {
                    last_paint = Instant::now();
                    ctx.request_repaint();
                }
            },
            &cancel,
        )
        .map_err(|e| e.to_string());
        *result.lock().unwrap_or_else(|p| p.into_inner()) = Some(r);
        ctx.request_repaint();
    });
    i
}

/// A thin progress rail, ice on the track. Drawn straight from the bytes on disk: an animated
/// value asks for a frame every time it moves, which pins the window while a download runs.
fn progress(ui: &mut egui::Ui, frac: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), egui::Sense::hover());
    let shown = frac.clamp(0.0, 1.0);
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(3), SURFACE_300);
    let mut fill = rect;
    fill.set_width((rect.width() * shown).max(6.0));
    p.rect_filled(fill, CornerRadius::same(3), ICE);
}
