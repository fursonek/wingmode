//! Voice in Settings: getting the speech models, and picking a voice.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use egui::{Align, CornerRadius, Layout, vec2};
use wingmode_voice::model;

use super::{BARS, Install, push_level};
use crate::app::WingmodeApp;
use crate::app::settings::Tab;
use crate::app::window::Window;
use crate::style::*;
use crate::widgets::*;

impl WingmodeApp {
    /// Whether the Bangla STT tab is selected (reads live settings, never stale disk state).
    pub(in crate::app) fn bangla_selected(&self) -> bool {
        matches!(
            self.settings
                .voice_model
                .trim()
                .to_ascii_lowercase()
                .as_str(),
            "bangla" | "omni"
        )
    }

    /// The STT pack for the currently selected tab.
    pub(in crate::app) fn selected_stt_pack(&self) -> &'static model::Pack {
        if self.bangla_selected() {
            &model::BANGLA_STT
        } else {
            &model::PARAKEET
        }
    }

    pub(super) fn start_install(&mut self, ctx: &egui::Context) {
        let active = *self.selected_stt_pack();
        if self.bangla_selected() {
            self.voice.bangla_error = None;
            self.voice.bangla_install = Some(install(ctx, active));
        } else {
            self.voice.parakeet_error = None;
            self.voice.parakeet_install = Some(install(ctx, active));
        }
    }

    /// Speech to text is ready to use.
    pub(in crate::app) fn hears(&self) -> bool {
        let downloading = if self.bangla_selected() {
            self.voice.bangla_install.is_some()
        } else {
            self.voice.parakeet_install.is_some()
        };
        !downloading && model::pack_installed(self.selected_stt_pack()).is_some()
    }

    /// Speech to text in Settings: download it, or say that it is there.
    pub(in crate::app) fn hearing_row(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let is_omni = self.bangla_selected();
        let active = self.selected_stt_pack();
        let current_install = if is_omni {
            &self.voice.bangla_install
        } else {
            &self.voice.parakeet_install
        };
        if let Some(i) = current_install {
            let id = if is_omni {
                "voice-progress-stt-bn"
            } else {
                "voice-progress-stt-eu"
            };
            download_row(ui, id, None, i);
            return;
        }
        ui.horizontal(|ui| {
            if model::pack_installed(active).is_some() {
                note(
                    ui,
                    if is_omni {
                        "Ready · Bangla, English and more"
                    } else {
                        "Ready · 25 languages"
                    },
                    false,
                );
                if self.window == Some(Window::Welcome) {
                    return;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_space(-BUTTON_PAD);
                    if small_button(ui, "Remove", ButtonStyle::Ghost)
                        .on_hover_text(format!(
                            "Delete the speech model from this PC ({:.0} MB)",
                            active.bytes as f64 / 1_048_576.0
                        ))
                        .clicked()
                        && !self.demo
                    {
                        // The engine may have it open; it is loaded again when it comes back.
                        self.forget_engine();
                        let res = model::uninstall_pack(active).err().map(|e| e.to_string());
                        if is_omni {
                            self.voice.bangla_error = res;
                        } else {
                            self.voice.parakeet_error = res;
                        }
                    }
                });
            } else {
                let words = if is_omni {
                    "Not downloaded · 189 MB · Bangla + English"
                } else {
                    "Not downloaded · 466 MB · English, Polish and 23 more"
                };
                note(ui, words, false);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if small_button(ui, "Download", ButtonStyle::Primary).clicked() {
                        self.start_install(&ctx);
                    }
                });
            }
        });
        let err = if is_omni {
            &self.voice.bangla_error
        } else {
            &self.voice.parakeet_error
        };
        if let Some(e) = err {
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
            download_row(ui, "voice-progress-tts", None, i);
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
                    let playing = self.speech.speaking() && !self.speech.speaking_bangla();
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

    /// The Bengali voice in Settings: downloaded separately only when requested.
    pub(in crate::app) fn bangla_voice_row(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        if let Some(i) = &self.voice.bangla_speech_install {
            download_row(ui, "voice-progress-bn-tts", None, i);
            return;
        }
        if model::pack_installed(&model::BANGLA_VOICE).is_none() {
            ui.horizontal(|ui| {
                note(
                    ui,
                    "Not downloaded · 87 MB · Bengali (Female & Male)",
                    false,
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if small_button(ui, "Download", ButtonStyle::Primary).clicked() {
                        self.voice.bangla_speech_error = None;
                        self.voice.bangla_speech_install = Some(install(&ctx, model::BANGLA_VOICE));
                    }
                });
            });
        } else {
            ui.horizontal(|ui| {
                let voices = crate::speak::BANGLA_VOICE_NAMES;
                let count = voices.len() as i32;
                let n = self.settings.bangla_voice_style.clamp(0, count - 1);
                let back = small_button(ui, "‹", ButtonStyle::Secondary);
                name_it(&back, egui::Role::Button, "Bangla voice before");
                if back.clicked() {
                    let next_v = (n + count - 1) % count;
                    self.settings.bangla_voice_style = next_v;
                    self.speech.set_bangla_style(next_v);
                    self.save_settings();
                    self.preview_bangla_voice();
                }
                ui.scope(|ui| {
                    note(
                        ui,
                        &format!("Voice {} of {count} · {}", n + 1, voices[n as usize]),
                        false,
                    );
                })
                .response
                .on_hover_text(
                    "Indic Tiny TTS Bengali (24 kHz, AI4Bharat Rasa) with English-to-Bengali pronunciation lexicon.",
                );
                let next = small_button(ui, "›", ButtonStyle::Secondary);
                name_it(&next, egui::Role::Button, "Next Bangla voice");
                if next.clicked() {
                    let next_v = (n + 1) % count;
                    self.settings.bangla_voice_style = next_v;
                    self.speech.set_bangla_style(next_v);
                    self.save_settings();
                    self.preview_bangla_voice();
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_space(-BUTTON_PAD);
                    let playing = self.speech.speaking_bangla();
                    let label = if playing { "Stop" } else { "Listen" };
                    if small_button(ui, label, ButtonStyle::Ghost).clicked() {
                        if playing {
                            self.speech.stop();
                        } else {
                            self.preview_bangla_voice();
                        }
                    }
                    if small_button(ui, "Remove", ButtonStyle::Ghost)
                        .on_hover_text(format!(
                            "Delete the Bengali voice from this PC ({:.0} MB)",
                            model::BANGLA_VOICE.bytes as f64 / 1_048_576.0
                        ))
                        .clicked()
                        && !self.demo
                    {
                        self.speech.forget_bangla();
                        self.voice.bangla_speech_error =
                            model::uninstall_pack(&model::BANGLA_VOICE)
                                .err()
                                .map(|e| e.to_string());
                    }
                });
            });
            if self.speech.speaking() {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        }
        if let Some(e) = &self.voice.bangla_speech_error {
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

    fn preview_bangla_voice(&mut self) {
        self.speech.say("ফাইলটি ডেস্কটপে সংরক্ষণ করা হয়েছে।", 0);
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
                let pack = self.selected_stt_pack();
                let fake = Install {
                    done: Arc::new(AtomicU64::new(pack.bytes * 37 / 100)),
                    total: Arc::new(AtomicU64::new(pack.bytes)),
                    cancel: Arc::default(),
                    result: Arc::default(),
                };
                if self.bangla_selected() {
                    self.voice.bangla_install = Some(fake);
                } else {
                    self.voice.parakeet_install = Some(fake);
                }
            }
            _ => self.demo_page(Tab::Voice),
        }
    }
}

/// Voices built into the natural voice model.
const SPEAKERS: i32 = 10;

impl WingmodeApp {
    /// The speech to text language in Settings: which recognizer to use.
    pub(in crate::app) fn voice_model_row(&mut self, ui: &mut egui::Ui) {
        let current = self.settings.voice_model.trim().to_ascii_lowercase();
        let mut pick = usize::from(matches!(current.as_str(), "bangla" | "omni"));
        if segmented(
            ui,
            egui::Id::unique("voice-model"),
            &["European 25", "Bangla"],
            &mut pick,
        ) {
            let next = if pick == 1 { "bangla" } else { "parakeet" };
            let was_bangla = matches!(current.as_str(), "bangla" | "omni");
            if was_bangla != (pick == 1) {
                self.settings.voice_model = next.into();
                self.save_settings();
                self.forget_engine();
            }
        }
    }
}

/// How far a download is, with a way to stop it.
fn download_row(ui: &mut egui::Ui, id: &'static str, label: Option<&str>, i: &Install) {
    let done = i.done.load(Ordering::Relaxed);
    let total = i.total.load(Ordering::Relaxed).max(1);
    progress(ui, id, done as f32 / total as f32);
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let mb = |b: u64| b as f64 / 1_048_576.0;
        let text = match label {
            Some(l) => format!("{l} · {:.0} / {:.0} MB", mb(done), mb(total)),
            None => format!("{:.0} / {:.0} MB", mb(done), mb(total)),
        };
        note(ui, &text, false);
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
fn progress(ui: &mut egui::Ui, id: &'static str, frac: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), egui::Sense::hover());
    let shown =
        ui.ctx()
            .animate_value_with_time(egui::Id::unique(id), frac.clamp(0.0, 1.0), motion(0.25));
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(3), SURFACE_300);
    let mut fill = rect;
    fill.set_width((rect.width() * shown).max(6.0));
    p.rect_filled(fill, CornerRadius::same(3), ICE);
}
