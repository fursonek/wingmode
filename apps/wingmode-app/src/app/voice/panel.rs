//! Voice in Settings: getting the speech models, and picking a voice.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use egui::{Align, CornerRadius, Layout, vec2};
use wingmode_voice::model;

use super::{BARS, Install, push_level};
use crate::app::WingmodeApp;
use crate::app::settings::{Tab, switch_row};
use crate::app::window::Window;
use crate::speak::Pick;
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

    /// "Hey Wingmode" in Settings. Switching it on downloads its model the first time.
    pub(in crate::app) fn wake_row(&mut self, ui: &mut egui::Ui) {
        if switch_row(
            ui,
            "Hands-free: say “Hey Wingmode”",
            "The microphone stays on and is only checked for these words, on this computer. A 17 MB download the first time",
            &mut self.settings.wake_word,
        ) {
            self.voice.wake_error = None;
            self.voice.wake_retry = 0.0;
            if self.settings.wake_word
                && !self.demo
                && self.voice.wake_install.is_none()
                && model::pack_installed(&model::WAKE).is_none()
            {
                self.voice.wake_install = Some(install(ui.ctx(), model::WAKE));
            }
            self.save_settings();
        }
        if let Some(i) = &self.voice.wake_install {
            ui.add_space(8.0);
            download_row(ui, i);
        }
        if let Some(e) = &self.voice.wake_error {
            ui.add_space(6.0);
            note(ui, e, true);
        }
    }

    /// Lets go of the speech engine, so the next recording loads it afresh.
    pub(super) fn forget_engine(&mut self) {
        self.voice.engine = Arc::default();
        self.voice.loading = false;
    }

    pub(in crate::app) fn voice_pick(&self) -> Pick {
        match self.settings.voice.as_str() {
            GEORGE => Pick::George,
            _ => Pick::Supertonic(self.settings.voice_speaker),
        }
    }

    /// The natural voice in Settings: pick one, download it, hear it.
    pub(in crate::app) fn natural_voice_row(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        if let Some(i) = &self.voice.speech_install {
            download_row(ui, i);
            return;
        }
        let george = self.voice_pick() == Pick::George;
        ui.horizontal(|ui| {
            for (name, id, on) in [
                ("George · British", GEORGE, george),
                ("Supertonic", "supertonic", !george),
            ] {
                let style = if on {
                    ButtonStyle::Primary
                } else {
                    ButtonStyle::Secondary
                };
                if small_button(ui, name, style).clicked() && !on {
                    self.speech.stop();
                    self.voice.speech_error = None;
                    self.settings.voice = id.into();
                    self.save_settings();
                }
            }
        });
        ui.add_space(8.0);
        let (pack, about) = if george {
            (model::KOKORO, "Not downloaded · 334 MB · English only")
        } else {
            (
                model::VOICE,
                "Not downloaded · 129 MB · English, Polish and 29 more",
            )
        };
        ui.horizontal(|ui| {
            if model::pack_installed(&pack).is_none() {
                note(ui, about, false);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if small_button(ui, "Download", ButtonStyle::Primary).clicked() {
                        self.voice.speech_error = None;
                        self.voice.speech_install = Some(install(&ctx, pack));
                    }
                });
                return;
            }
            if george {
                note(ui, "Ready · other languages use Supertonic", false);
            } else {
                self.speaker_row(ui);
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
        if let Some(e) = &self.voice.speech_error {
            ui.add_space(6.0);
            note(ui, e, true);
        }
    }

    /// One of Supertonic's ten speakers.
    fn speaker_row(&mut self, ui: &mut egui::Ui) {
        let n = self.settings.voice_speaker.clamp(0, SPEAKERS - 1);
        let back = small_button(ui, "‹", ButtonStyle::Secondary);
        name_it(&back, egui::Role::Button, "Voice before");
        note(ui, &format!("Voice {} of {SPEAKERS}", n + 1), false);
        let next = small_button(ui, "›", ButtonStyle::Secondary);
        name_it(&next, egui::Role::Button, "Next voice");
        let step = match (back.clicked(), next.clicked()) {
            (true, _) => SPEAKERS - 1,
            (_, true) => 1,
            _ => return,
        };
        self.settings.voice_speaker = (n + step) % SPEAKERS;
        self.save_settings();
        self.preview_voice();
    }

    fn preview_voice(&mut self) {
        let pick = self.voice_pick();
        let text = if pick == Pick::George {
            "Done. Your shopping list is on the desktop. Shall I send it to Marta at 3:45 PM?"
        } else {
            "Done. Your shopping list is on the desktop. Gotowe, lista jest na pulpicie."
        };
        self.speech.say(text, pick);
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

/// George, as `settings.json` names him.
const GEORGE: &str = "george";
/// Voices built into Supertonic.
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
        let r = model::install_pack(
            &pack,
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
    i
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
