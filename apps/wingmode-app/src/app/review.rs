//! The review card: one question before anything permanent, with what exactly would happen.

use std::time::Duration;

use eframe::egui::{self, Align, CornerRadius, Key, Layout, Margin, Sense, Stroke, vec2};
use wingmode_core::{RiskClass, escape_untrusted_text};

use super::WingmodeApp;
use crate::flight::{HOLD_TIMEOUT, HoldAnswer};
use crate::style::*;
use crate::widgets::*;

/// Ignore Approve clicks right after the card appears (prevents clickjacking and stray taps).
const REVIEW_SETTLE: Duration = Duration::from_millis(400);

impl WingmodeApp {
    pub(super) fn review_card(&mut self, ui: &mut egui::Ui) {
        let Some(h) = &self.hold else { return };
        let danger = matches!(h.class, RiskClass::Delete | RiskClass::Pay);
        let tone = if danger { DANGER } else { ICE };
        let question = escape_untrusted_text(&h.question);
        let next = h.next.as_deref().map(escape_untrusted_text);
        let why = escape_untrusted_text(&h.why);
        let app = h.app.as_deref().map(escape_untrusted_text);
        let wp = h.waypoint;
        let wp_text = h.waypoint_text.as_deref().map(escape_untrusted_text);
        let class = h.class;
        let elapsed = h.shown.elapsed();
        let settled = elapsed >= REVIEW_SETTLE;
        if !settled {
            ui.ctx().request_repaint_after(REVIEW_SETTLE - elapsed);
        }
        let left = HOLD_TIMEOUT.saturating_sub(elapsed);
        let left_frac = left.as_secs_f32() / HOLD_TIMEOUT.as_secs_f32();
        let mut answer = None;

        let card = card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                section_caption(ui, wingmode_theme::calls::HOLD, tone);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let s = left.as_secs();
                    readout(
                        ui,
                        &format!("cancels by itself in {}:{:02}", s / 60, s % 60),
                    );
                });
            });
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(&question)
                    .font(sans_bold(18.0))
                    .color(INK),
            );
            ui.add_space(10.0);

            // What exactly would happen, in real values.
            egui::Frame::new()
                .fill(SURFACE_300)
                .stroke(Stroke::new(1.0, LINE))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::symmetric(14, 12))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 7.0;
                    if let Some(n) = &next {
                        detail_row(ui, "Action", |ui| {
                            ui.label(egui::RichText::new(n).font(mono(13.0)).color(INK));
                        });
                    }
                    if let Some(a) = &app {
                        detail_row(ui, "App", |ui| {
                            ui.label(egui::RichText::new(a).font(mono(13.0)).color(INK));
                        });
                    }
                    if wp > 0 {
                        detail_row(ui, "Waypoint", |ui| {
                            let words = match &wp_text {
                                Some(t) => format!("WP {wp:02} · {t}"),
                                None => format!("WP {wp:02}"),
                            };
                            ui.label(egui::RichText::new(words).font(sans(14.0)).color(INK));
                        });
                    }
                    detail_row(ui, "Risk", |ui| {
                        ui.label(
                            egui::RichText::new(class_word(class))
                                .font(sans(14.0))
                                .color(if danger { DANGER } else { INK }),
                        );
                    });
                    if !why.is_empty() {
                        detail_row(ui, "Rule", |ui| {
                            ui.label(egui::RichText::new(&why).font(mono(12.0)).color(INK_MUTED));
                        });
                    }
                });
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                let style = if danger {
                    ButtonStyle::Danger
                } else {
                    ButtonStyle::Primary
                };
                ui.add_enabled_ui(settled, |ui| {
                    if button(ui, verb(class), style).clicked() && settled {
                        answer = Some(HoldAnswer::Approve);
                    }
                });
                if button(ui, "Edit first", ButtonStyle::Secondary)
                    .on_hover_text("Stop here and take the controls yourself")
                    .clicked()
                {
                    answer = Some(HoldAnswer::EditFirst);
                }
                let cancel = button(ui, "Cancel", ButtonStyle::Ghost);
                if self.focus_cancel {
                    cancel.request_focus();
                    self.focus_cancel = false;
                    ui.ctx().request_repaint();
                }
                if cancel.clicked() {
                    answer = Some(HoldAnswer::Cancel);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    readout(ui, "answer with your own click or key");
                });
            });
        });

        // The time left, as an ice line along the bottom of the card that shrinks to nothing.
        let r = card.response.rect;
        let (bar, _) = ui.allocate_exact_size(vec2(r.width(), 2.0), Sense::hover());
        ui.painter().hline(
            bar.left()..=bar.left() + bar.width() * left_frac,
            bar.center().y,
            Stroke::new(2.0, alpha(tone, 0.7)),
        );

        if ui.input(|i| i.key_pressed(Key::Escape)) {
            answer = Some(HoldAnswer::Cancel);
        }
        if let Some(a) = answer {
            self.answer(a);
        }
    }
}
