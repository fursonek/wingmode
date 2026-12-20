//! Settings: the key, the model, what Wingmode sees, quick actions, start-up, the step limit.

use eframe::egui::{self, Align, Id, Key, Layout, Ui};
use wingmode_config::mask;

use super::{Panel, WingmodeApp, env_key};
use crate::settings::{EFFORTS, MODELS, PROVIDERS, SEES};
use crate::style::*;
use crate::tray;
use crate::widgets::*;

/// A settings row: words on the left, the control on the right.
fn row(ui: &mut Ui, title: &str, hint: &str, control: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(egui::RichText::new(title).font(sans_bold(14.0)).color(INK));
            ui.label(egui::RichText::new(hint).font(sans(12.5)).color(INK_MUTED));
        });
        ui.with_layout(Layout::right_to_left(Align::Center), control);
    });
}

impl WingmodeApp {
    pub(super) fn settings_panel(&mut self, ui: &mut Ui) {
        let now = ui.input(|i| i.time);
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                heading(ui, "Settings");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if icon_button(ui, false, "Close (Esc)", draw_close).clicked() {
                        self.set_panel(now, Panel::None);
                        self.focus_task = true;
                    }
                });
            });
            ui.add_space(10.0);
            section_caption(ui, "Provider", INK_MUTED);
            let mut p = PROVIDERS
                .iter()
                .position(|pr| pr.id == self.settings.provider)
                .unwrap_or(0);
            let plabels: Vec<&str> = PROVIDERS.iter().map(|pr| pr.seg).collect();
            let ptips: Vec<&str> = PROVIDERS.iter().map(|pr| pr.label).collect();
            if segmented(&mut *ui, Id::unique("provider"), &plabels, &mut p, &ptips) {
                self.settings.provider = PROVIDERS[p].id.into();
                self.settings.save();
                self.reload_key();
            }
            ui.add_space(10.0);
            self.key_section(ui);
            ui.add_space(14.0);
            rule(ui);
            ui.add_space(12.0);

            if self.settings.provider_choice().id == "claude" {
                // The Claude model and how hard it thinks.
                ui.columns(2, |cols| {
                    section_caption(&mut cols[0], "Model", INK_MUTED);
                    let mut m = MODELS
                        .iter()
                        .position(|m| m.id == self.settings.model)
                        .unwrap_or(0);
                    let segs: Vec<&str> = MODELS.iter().map(|m| m.seg).collect();
                    let tips: Vec<&str> = MODELS.iter().map(|m| m.label).collect();
                    if segmented(&mut cols[0], Id::unique("model"), &segs, &mut m, &tips) {
                        self.settings.model = MODELS[m].id.into();
                        self.settings.save();
                    }
                    let price = MODELS[m].price;
                    readout(
                        &mut cols[0],
                        &format!("${:.2} / ${:.2} per M tokens", price.0, price.1),
                    );

                    section_caption(&mut cols[1], "Effort", INK_MUTED);
                    let mut e = EFFORTS
                        .iter()
                        .position(|e| *e == self.settings.effort)
                        .unwrap_or(0);
                    let labels: Vec<String> = EFFORTS.iter().map(|e| e.to_uppercase()).collect();
                    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
                    if segmented(&mut cols[1], Id::unique("effort"), &labels, &mut e, &[]) {
                        self.settings.effort = EFFORTS[e].into();
                        self.settings.save();
                    }
                    readout(
                        &mut cols[1],
                        match e {
                            0 => "quickest, fine for most tasks",
                            1 => "for tricky screens",
                            _ => "for long multi-app tasks",
                        },
                    );
                });
            } else {
                let pr = self.settings.provider_choice();
                section_caption(ui, "Model ID", INK_MUTED);
                let med = egui::TextEdit::singleline(&mut self.settings.custom_model)
                    .hint_text(egui::RichText::new(pr.default_model).color(INK_MUTED))
                    .font(mono(13.0))
                    .desired_width(ui.available_width());
                if field(ui, med).changed() {
                    self.settings.save();
                }
                if pr.id == "local" {
                    ui.add_space(8.0);
                    section_caption(ui, "Base URL", INK_MUTED);
                    let bed = egui::TextEdit::singleline(&mut self.settings.custom_base_url)
                        .hint_text(egui::RichText::new(pr.base_url).color(INK_MUTED))
                        .font(mono(13.0))
                        .desired_width(ui.available_width());
                    if field(ui, bed).changed() {
                        self.settings.save();
                    }
                }
            }
            ui.add_space(12.0);

            section_caption(ui, "What Wingmode sees", INK_MUTED);
            let mut s = SEES
                .iter()
                .position(|(v, ..)| *v == self.settings.sees)
                .unwrap_or(0);
            let labels: Vec<String> = SEES.iter().map(|(_, l, _)| l.to_uppercase()).collect();
            let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
            if segmented(ui, Id::unique("sees"), &labels, &mut s, &[]) {
                self.settings.sees = SEES[s].0.into();
                self.settings.save();
            }
            readout(ui, SEES[s].2);
            ui.add_space(14.0);
            rule(ui);
            ui.add_space(12.0);

            ui.spacing_mut().item_spacing.y = 12.0;
            row(
                ui,
                "Quick actions",
                "Scrolling, shortcuts and clear clicks run without asking the model",
                |ui| {
                    if switch(ui, &mut self.settings.reflex).changed() {
                        self.settings.save();
                    }
                },
            );
            row(
                ui,
                "Voice sends itself",
                "Stop talking and Wingmode flies it; off: check the words, then Enter",
                |ui| {
                    if switch(ui, &mut self.settings.voice_send).changed() {
                        self.settings.save();
                    }
                },
            );
            row(
                ui,
                "Start with Windows",
                "Waits in the tray; Ctrl Space opens it",
                |ui| {
                    let mut on = self.starts_with_windows;
                    if switch(ui, &mut on).changed() {
                        match tray::set_autostart(on) {
                            Ok(()) => self.starts_with_windows = on,
                            Err(e) => self.key_note = Some((e, true)),
                        }
                    }
                },
            );
            row(
                ui,
                "Step limit",
                "Wingmode stops and hands back after this many steps",
                |ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(96.0, 28.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            if stepper(ui, &mut self.settings.max_steps, 3..=40) {
                                self.settings.save();
                            }
                        },
                    );
                },
            );
            ui.add_space(2.0);
            rule(ui);
            ui.add_space(10.0);
            let prov_label = self.settings.provider_choice().label;
            readout(
                ui,
                &format!("Screens go only to {prov_label}. The flight log stays on this PC."),
            );
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if small_button(ui, "Quit Wingmode", ButtonStyle::Ghost).clicked() {
                        tray::QUITTING.store(true, std::sync::atomic::Ordering::SeqCst);
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    if small_button(ui, "Show welcome", ButtonStyle::Ghost).clicked() {
                        self.welcome_step = 0;
                        self.welcome_since = now;
                        self.set_panel(now, Panel::Welcome);
                    }
                });
            });
        });
    }

    /// The active provider API key: paste, save, test, remove.
    pub(super) fn key_section(&mut self, ui: &mut Ui) {
        let pr = self.settings.provider_choice();
        section_caption(ui, &format!("{} API key", pr.label), INK_MUTED);
        let testing = self.key_test.is_some();
        ui.horizontal(|ui| {
            let hint = match &self.key {
                Some(k) => format!("Stored · {} · paste to replace", mask(k)),
                None if pr.id == "claude" && env_key() => "Using key from the environment".into(),
                None => pr.key_hint.into(),
            };
            let typed = !self.key_input.trim().is_empty();
            let right = if typed {
                76.0
            } else if self.key.is_some() {
                170.0
            } else {
                0.0
            };
            let edit = egui::TextEdit::singleline(&mut self.key_input)
                .password(true)
                .hint_text(egui::RichText::new(hint).color(INK_MUTED))
                .font(mono(13.0))
                .desired_width(ui.available_width() - right);
            let r = field(ui, edit);
            if self.key.is_none() && !env_key() && self.key_input.is_empty() && !r.has_focus() {
                r.request_focus();
            }
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if typed {
                if button(ui, "Save", ButtonStyle::Primary).clicked() || enter {
                    self.save_key();
                }
            } else if self.key.is_some() {
                if button(ui, "Remove", ButtonStyle::Ghost)
                    .on_hover_text("Delete the key from Windows Credential Manager")
                    .clicked()
                {
                    self.remove_key();
                }
                if button(
                    ui,
                    if testing { "Testing" } else { "Test" },
                    ButtonStyle::Secondary,
                )
                .on_hover_text("Ask Claude whether the key works (free)")
                .clicked()
                    && !testing
                {
                    self.test_key();
                }
            }
        });
        ui.add_space(2.0);
        let words = match &self.key_note {
            Some((n, bad)) => (n.as_str(), *bad),
            None => (
                "Kept in Windows Credential Manager, never in a file.",
                false,
            ),
        };
        if testing {
            ui.horizontal(|ui| {
                spinner(ui, ICE);
                note(ui, words.0, words.1);
            });
        } else {
            note(ui, words.0, words.1);
        }
    }
}
