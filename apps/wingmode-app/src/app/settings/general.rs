//! Settings, Flight, Voice and App.

use std::sync::atomic::Ordering;

use egui::{Align, Event, Id, Key, Layout, Ui, vec2};

use super::{presets, section_card, setting_row, switch_row, title};
use crate::app::WingmodeApp;
use crate::shortcut::Keys;
use crate::style::*;
use crate::tray;
use crate::widgets::*;

/// The choices for `Settings::sees`: value, label, hint.
const SEES: [(&str, &str, &str); 3] = [
    (
        "auto",
        "Auto",
        "Reads the app's controls when it can, adds a screenshot when it must",
    ),
    (
        "pixels",
        "Screenshots",
        "Always looks at the screen, never at the app's controls",
    ),
    (
        "both",
        "Both",
        "Controls and a screenshot every step: steadiest, costs the most",
    ),
];

/// The choices for `Settings::animations`: value, label, hint.
const ANIMATIONS: [(&str, &str, &str); 3] = [
    (
        "system",
        "As in Windows",
        "Moves, unless animation effects are off in Windows",
    ),
    ("on", "On", "Moves, whatever Windows says"),
    (
        "off",
        "Off",
        "Nothing slides, fades or breathes: every change is there at once",
    ),
];

#[derive(Default)]
pub struct GeneralPage {
    /// Waiting for the person to press a new shortcut.
    recording: bool,
    /// Keys the shortcut thread is trying.
    trying: Option<Keys>,
    shortcut_note: Option<(String, bool)>,
    autostart_error: Option<String>,
}

/// A line between two settings of one card.
fn between(ui: &mut Ui) {
    ui.add_space(12.0);
    rule(ui);
    ui.add_space(12.0);
}

impl WingmodeApp {
    pub(super) fn flight_page(&mut self, ui: &mut Ui) {
        title(ui, "Flight");
        section_card(ui, |ui| {
            caption(ui, "What Wingmode sees");
            ui.add_space(6.0);
            let mut s = SEES
                .iter()
                .position(|(v, ..)| *v == self.settings.sees)
                .unwrap_or(0);
            let labels = SEES.map(|(_, l, _)| l);
            if segmented(ui, Id::unique("sees"), &labels, &mut s) {
                self.settings.sees = SEES[s].0.into();
                self.save_settings();
            }
            ui.add_space(6.0);
            note(ui, SEES[s].2, false);
        });
        section_card(ui, |ui| {
            caption(ui, "Stop a flight after");
            ui.add_space(8.0);
            let steps = presets(
                ui,
                "max-steps",
                &[15, 40, 100],
                self.settings.max_steps,
                |n| format!("{n} steps"),
            );
            if let Some(n) = steps {
                self.settings.max_steps = n;
                self.save_settings();
            }
            ui.add_space(8.0);
            let budget = presets(
                ui,
                "budget",
                &[0.25, 1.0, 5.0, 0.0],
                self.settings.budget_usd,
                |usd| {
                    if usd == 0.0 {
                        "Any cost".into()
                    } else {
                        format!("${usd:.2}")
                    }
                },
            );
            if let Some(usd) = budget {
                self.settings.budget_usd = usd;
                self.save_settings();
            }
            ui.add_space(6.0);
            let known = self.setup.as_ref().is_ok_and(|s| s.price().is_some());
            let words = if known || self.settings.budget_usd == 0.0 {
                "Whichever comes first; the controls come back to you"
            } else {
                "Wingmode has no price for this model, so only the steps count"
            };
            note(ui, words, false);
        });
        section_card(ui, |ui| {
            if switch_row(
                ui,
                "Quick actions",
                "“Scroll down”, “open Spotify” or “click Save” run at once, without asking the model",
                &mut self.settings.reflex,
            ) {
                self.save_settings();
            }
        });
    }

    pub(super) fn voice_page(&mut self, ui: &mut Ui) {
        title(ui, "Voice");
        section_card(ui, |ui| {
            caption(ui, "Hearing you");
            ui.add_space(6.0);
            body(
                ui,
                "Parakeet turns speech into text on this computer: no audio leaves it.",
            );
            ui.add_space(8.0);
            self.hearing_row(ui);
            between(ui);
            if switch_row(
                ui,
                "Fly as soon as I stop talking",
                "Off: the words wait in the field for you to check and press Enter",
                &mut self.settings.voice_send,
            ) {
                self.save_settings();
            }
            ui.add_space(12.0);
            if switch_row(
                ui,
                "Listen for a follow-up",
                "After a spoken task, the microphone stays open a few seconds for the next one",
                &mut self.settings.follow_up,
            ) {
                self.save_settings();
            }
        });
        section_card(ui, |ui| {
            if switch_row(
                ui,
                "Answer out loud",
                "After a spoken task, Wingmode says its questions and results in your language",
                &mut self.settings.speak,
            ) {
                if !self.settings.speak {
                    self.speech.stop();
                }
                self.save_settings();
            }
            if self.settings.speak {
                between(ui);
                body(
                    ui,
                    "The natural voice is made on this computer too. Without it, Wingmode uses a Windows voice.",
                );
                ui.add_space(8.0);
                self.natural_voice_row(ui);
            }
        });
        note(
            ui,
            "Parakeet TDT 0.6B v3 is by NVIDIA (CC BY 4.0), Supertonic 3 by Supertone (OpenRAIL-M).",
            false,
        );
    }

    pub(super) fn app_page(&mut self, ui: &mut Ui) {
        title(ui, "App");
        section_card(ui, |ui| {
            self.shortcut_section(ui);
            between(ui);
            setting_row(
                ui,
                "Start with Windows",
                "Waits in the tray until you call it",
                |ui| {
                    let mut on = self.starts_with_windows;
                    if switch(ui, "Start with Windows", &mut on).changed() && !self.demo {
                        self.page.general.autostart_error = None;
                        match tray::set_autostart(on) {
                            Ok(()) => self.starts_with_windows = on,
                            Err(e) => self.page.general.autostart_error = Some(e),
                        }
                    }
                },
            );
            if let Some(e) = &self.page.general.autostart_error {
                note(ui, e, true);
            }
        });
        section_card(ui, |ui| {
            caption(ui, "Animations");
            ui.add_space(6.0);
            let mut a = ANIMATIONS
                .iter()
                .position(|(v, ..)| *v == self.settings.animations)
                .unwrap_or(0);
            let labels = ANIMATIONS.map(|(_, l, _)| l);
            if segmented(ui, Id::unique("animations"), &labels, &mut a) {
                self.settings.animations = ANIMATIONS[a].0.into();
                self.save_settings();
            }
            ui.add_space(6.0);
            note(ui, ANIMATIONS[a].2, false);
        });
        section_card(ui, |ui| {
            caption(ui, "Keys");
            ui.add_space(8.0);
            ui.spacing_mut().item_spacing.y = 8.0;
            let call = self.shortcut.label();
            for (k, d) in [
                (call.as_str(), "Tap and speak, or hold while you speak"),
                ("Esc+Esc", "Take the controls back, from anywhere"),
                ("Enter", "Approve what Wingmode asks about"),
                ("Esc", "Say no, stop listening, or close"),
            ] {
                let row = vec2(ui.available_width(), 20.0);
                ui.allocate_ui_with_layout(row, Layout::left_to_right(Align::Center), |ui| {
                    let left = ui.cursor().left();
                    keycaps(ui, k);
                    ui.add_space(left + 150.0 - ui.cursor().left());
                    ui.label(egui::RichText::new(d).font(sans(12.5)).color(INK_MUTED));
                });
            }
        });
        note(ui, concat!("Wingmode ", env!("CARGO_PKG_VERSION")), false);
    }

    fn shortcut_section(&mut self, ui: &mut Ui) {
        self.poll_shortcut(ui.ctx());
        let recording = self.page.general.recording;
        setting_row(
            ui,
            "Shortcut",
            if recording {
                "Press the new keys now, or Esc to keep the old ones"
            } else {
                "Calls Wingmode from any app"
            },
            |ui| {
                let word = if recording { "Cancel" } else { "Change" };
                if small_button(ui, word, ButtonStyle::Secondary).clicked() {
                    self.page.general.recording = !recording;
                    self.page.general.shortcut_note = None;
                }
            },
        );
        if recording {
            self.record_shortcut(ui);
        } else {
            ui.add_space(6.0);
            keycaps(ui, &self.shortcut.label());
        }
        if let Some((words, bad)) = &self.page.general.shortcut_note {
            ui.add_space(6.0);
            note(ui, words, *bad);
        } else if !self.quiet && !self.shortcut.registered.load(Ordering::SeqCst) {
            ui.add_space(6.0);
            note(
                ui,
                &format!(
                    "Another app already uses {}. Pick other keys, or close that app and start Wingmode again.",
                    self.shortcut.label()
                ),
                true,
            );
        }
    }

    fn record_shortcut(&mut self, ui: &mut Ui) {
        let pressed = ui.input_mut(|i| {
            let mut found = None;
            i.events.retain(|e| match e {
                Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    found = Some((*key, *modifiers));
                    false
                }
                _ => true,
            });
            found
        });
        let Some((key, mods)) = pressed else { return };
        if key == Key::Escape {
            self.page.general.recording = false;
            return;
        }
        match Keys::from_press(key, mods) {
            Some(k) => {
                self.page.general.recording = false;
                self.page.general.trying = Some(k);
                self.page.general.shortcut_note = None;
                self.shortcut.switch_to(k);
            }
            None => {
                self.page.general.shortcut_note = Some((
                    "Hold Ctrl or Alt with the key, or use a function key.".into(),
                    true,
                ));
            }
        }
    }

    /// The shortcut thread has tried the new keys: keep them, or say they are taken.
    fn poll_shortcut(&mut self, ctx: &egui::Context) {
        let Some(keys) = self.page.general.trying else {
            return;
        };
        if !self.shortcut.tried.load(Ordering::SeqCst) {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
            return;
        }
        self.page.general.trying = None;
        self.page.general.shortcut_note = Some(if self.shortcut.keys() == keys {
            self.settings.shortcut = keys.setting();
            self.save_settings();
            tray::refresh_tip();
            (format!("{} now calls Wingmode.", keys.label()), false)
        } else {
            (
                format!(
                    "{} belongs to another app, so {} stays.",
                    keys.label(),
                    self.shortcut.label()
                ),
                true,
            )
        });
    }
}
