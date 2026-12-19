//! The first-run welcome, in three steps: the key, who is the pilot, a first preview.

use eframe::egui::{self, Align, CornerRadius, Id, Layout, Sense, Stroke, Ui, vec2};

use super::{Panel, WingmodeApp};
use crate::style::*;
use crate::widgets::*;

const SAMPLE: &str = "Open Notepad and write a shopping list for pancakes";

enum Act {
    Next,
    Back,
    Finish,
    TryPreview,
}

impl WingmodeApp {
    pub(super) fn welcome(&mut self, ui: &mut Ui) {
        let now = ui.input(|i| i.time);
        let step = self.welcome_step.min(2);
        let mut act = None;
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());

            // Progress: three rails that fill with ice.
            ui.horizontal(|ui| {
                let w = (ui.available_width() - 60.0 - 2.0 * 6.0) / 3.0;
                for i in 0..3 {
                    let (r, _) = ui.allocate_exact_size(vec2(w, 4.0), Sense::hover());
                    let t = ui.ctx().animate_value_with_time(
                        Id::unique(("welcome-rail", i)),
                        if i <= step { 1.0 } else { 0.0 },
                        motion(0.3),
                    );
                    let p = ui.painter();
                    p.rect_filled(r, CornerRadius::same(2), LINE);
                    let mut fill = r;
                    fill.set_width(r.width() * t);
                    p.rect_filled(fill, CornerRadius::same(2), ICE);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    readout(ui, &format!("{} / 3", step + 1));
                });
            });
            ui.add_space(16.0);

            // Each step slides in from the right.
            let age = (now - self.welcome_since.max(self.panel_since)) as f32;
            let t = arrival(ui, age, motion(0.28));
            ui.horizontal(|ui| {
                ui.add_space((1.0 - t) * 18.0);
                ui.vertical(|ui| {
                    ui.multiply_opacity(t);
                    match step {
                        0 => self.welcome_key(ui),
                        1 => welcome_pilot(ui),
                        _ => welcome_preview(ui),
                    }
                });
            });

            ui.add_space(16.0);
            ui.horizontal(|ui| match step {
                0 => {
                    let ready = self.has_key();
                    let next = if ready {
                        button(ui, "Next", ButtonStyle::Primary)
                    } else {
                        button(ui, "Next", ButtonStyle::Secondary)
                    };
                    if next.clicked() {
                        act = Some(Act::Next);
                    }
                    if !ready {
                        readout(ui, "you can add the key later in Settings");
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if small_button(ui, "Skip the welcome", ButtonStyle::Ghost).clicked() {
                            act = Some(Act::Finish);
                        }
                    });
                }
                1 => {
                    if button(ui, "Next", ButtonStyle::Primary).clicked() {
                        act = Some(Act::Next);
                    }
                    if button(ui, "Back", ButtonStyle::Ghost).clicked() {
                        act = Some(Act::Back);
                    }
                }
                _ => {
                    if button(ui, "Try a preview", ButtonStyle::Primary)
                        .on_hover_text("Plans the sample task and shows it. Nothing is touched.")
                        .clicked()
                    {
                        act = Some(Act::TryPreview);
                    }
                    if button(ui, "Done", ButtonStyle::Ghost).clicked() {
                        act = Some(Act::Finish);
                    }
                    if button(ui, "Back", ButtonStyle::Ghost).clicked() {
                        act = Some(Act::Back);
                    }
                }
            });
        });

        let ctx = ui.ctx().clone();
        match act {
            Some(Act::Next) => {
                self.welcome_step = (step + 1).min(2);
                self.welcome_since = now;
            }
            Some(Act::Back) => {
                self.welcome_step = step.saturating_sub(1);
                self.welcome_since = now;
            }
            Some(Act::Finish) => {
                self.finish_welcome(now);
            }
            Some(Act::TryPreview) => {
                self.finish_welcome(now);
                self.settings.live = false;
                self.settings.save();
                self.task = SAMPLE.into();
                self.typed = SAMPLE.into();
                self.start(&ctx);
            }
            None => {}
        }
    }

    fn finish_welcome(&mut self, now: f64) {
        self.settings.onboarded = true;
        self.settings.save();
        self.welcome_step = 0;
        let next = if self.has_key() {
            Panel::None
        } else {
            Panel::Settings
        };
        self.set_panel(now, next);
        self.focus_task = true;
    }

    fn welcome_key(&mut self, ui: &mut Ui) {
        ui.label(
            egui::RichText::new("LET IT FLY.")
                .font(display_font(19.0))
                .color(INK),
        );
        ui.add_space(4.0);
        body(
            ui,
            "Wingmode does tasks on this PC for you: it reads the screen, plans each step with \
             Claude and moves the mouse and keyboard. First, a Claude API key.",
        );
        ui.add_space(12.0);
        self.key_section(ui);
    }
}

fn welcome_pilot(ui: &mut Ui) {
    ui.label(
        egui::RichText::new("YOU ARE THE PILOT.")
            .font(display_font(19.0))
            .color(INK),
    );
    ui.add_space(4.0);
    body(
        ui,
        "Wingmode flies only while you let it. Three things to know:",
    );
    ui.add_space(12.0);
    let item = |ui: &mut Ui, key: &str, title: &str, words: &str| {
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                vec2(110.0, 24.0),
                Layout::left_to_right(Align::Center),
                |ui| kbd(ui, key),
            );
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(egui::RichText::new(title).font(sans_bold(14.0)).color(INK));
                ui.label(egui::RichText::new(words).font(sans(13.0)).color(INK_MUTED));
            });
        });
        ui.add_space(8.0);
    };
    item(
        ui,
        "Esc Esc",
        "Press Esc twice to take over",
        "Anywhere, at any moment. Wingmode lets go at once and says: You have control.",
    );
    item(
        ui,
        "Mouse",
        "Look around freely",
        "Moving the mouse does not stop the flight.",
    );
    item(
        ui,
        "Your OK",
        "It holds before anything permanent",
        "Sending, paying, deleting or running a command waits for your own click.",
    );
    // The three calls, as they look on screen.
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        badge(ui, BadgeKind::Agent);
        badge(ui, BadgeKind::You);
        badge(ui, BadgeKind::Hold);
    });
}

fn welcome_preview(ui: &mut Ui) {
    ui.label(
        egui::RichText::new("START WITH A PREVIEW.")
            .font(display_font(19.0))
            .color(INK),
    );
    ui.add_space(4.0);
    body(
        ui,
        "Preview plans the first step and shows it, touching nothing. When the plan looks right, \
         press Run it, or switch the bar to Fly.",
    );
    ui.add_space(12.0);
    egui::Frame::new()
        .fill(SURFACE_300)
        .stroke(Stroke::new(1.0, LINE))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            section_caption(ui, "Try this", INK_MUTED);
            ui.add_space(2.0);
            ui.label(egui::RichText::new(SAMPLE).font(sans(15.0)).color(INK));
        });
    ui.add_space(8.0);
    readout(ui, "Ctrl Space opens Wingmode from anywhere, any time.");
}
