//! The review card in Aero Liquid style: circular countdown ring, calm human summary,
//! exact action line for safety transparency, and full-pill decision controls.

use std::f32::consts::{FRAC_PI_2, TAU};
use std::time::Duration;

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, Key, Layout, Margin, Pos2, Sense, Shape, Stroke,
    vec2,
};
use wingmode_core::{RiskClass, escape_untrusted_text};

use super::WingmodeApp;
use crate::flight::{HOLD_TIMEOUT, HoldAnswer};
use crate::style::*;
use crate::widgets::*;

/// Ignore Approve clicks right after the card appears (prevents clickjacking and stray taps).
const REVIEW_SETTLE: Duration = Duration::from_millis(400);

/// Paints a smooth circular countdown ring with remaining time centered inside.
fn countdown_ring(ui: &mut egui::Ui, left: Duration, frac: f32, tone: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(38.0, 38.0), Sense::hover());
    let p = ui.painter();
    let c = rect.center();
    let r = 16.0;
    p.circle_stroke(c, r, Stroke::new(2.2, alpha(INK_MUTED, 0.22)));
    let segs = 40;
    let sweep = TAU * frac.clamp(0.0, 1.0);
    if sweep > 0.02 {
        let pts: Vec<Pos2> = (0..=segs)
            .map(|i| {
                let a = -FRAC_PI_2 + sweep * (i as f32 / segs as f32);
                c + vec2(a.cos() * r, a.sin() * r)
            })
            .collect();
        p.add(Shape::line(pts, Stroke::new(2.4, tone)));
    }
    let s = left.as_secs();
    let label = if s >= 60 {
        format!("{}m", s.div_ceil(60))
    } else {
        format!("{s}s")
    };
    p.text(c, Align2::CENTER_CENTER, label, mono_bold(10.0), INK);
}

impl WingmodeApp {
    pub(super) fn review_card(&mut self, ui: &mut egui::Ui) {
        let Some(h) = &self.hold else { return };
        let danger = matches!(h.class, RiskClass::Delete | RiskClass::Pay);
        let tone = if danger { DANGER } else { ICE };
        let question = escape_untrusted_text(&h.question);
        let next = h.next.as_deref().map(escape_untrusted_text);
        let why = escape_untrusted_text(&h.why);
        let app = h.app.as_deref().map(escape_untrusted_text);
        let wp_text = h.waypoint_text.as_deref().map(escape_untrusted_text);
        let wp = h.waypoint;
        let class = h.class;
        let elapsed = h.shown.elapsed();
        let settled = elapsed >= REVIEW_SETTLE;
        if !settled {
            ui.ctx().request_repaint_after(REVIEW_SETTLE - elapsed);
        }
        let left = HOLD_TIMEOUT.saturating_sub(elapsed);
        let left_frac = left.as_secs_f32() / HOLD_TIMEOUT.as_secs_f32();
        let mut answer = None;

        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                countdown_ring(ui, left, left_frac, tone);
                ui.add_space(4.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(
                        egui::RichText::new(&question)
                            .font(sans_bold(15.5))
                            .color(INK),
                    );
                    let mut sub = Vec::new();
                    if let Some(a) = &app {
                        sub.push(a.as_str());
                    }
                    if let Some(wt) = &wp_text
                        && !wt.is_empty()
                    {
                        sub.push(wt.as_str());
                    }
                    sub.push(class_word(class));
                    ui.label(
                        egui::RichText::new(sub.join(" · "))
                            .font(sans(12.5))
                            .color(if danger { DANGER } else { INK_MUTED }),
                    );
                });
            });

            if next.is_some() || !why.is_empty() || wp > 0 {
                ui.add_space(10.0);
                let mut detail = Vec::new();
                if wp > 0 {
                    detail.push(format!("WP {wp:02}"));
                }
                if let Some(n) = &next {
                    detail.push(n.clone());
                }
                if !why.is_empty() {
                    detail.push(why);
                }
                egui::Frame::new()
                    .fill(SURFACE_300)
                    .stroke(Stroke::new(1.0, LINE))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            egui::RichText::new(detail.join(" · "))
                                .font(mono(11.5))
                                .color(INK_MUTED),
                        );
                    });
            }

            ui.add_space(12.0);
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
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let cancel = button(ui, "Cancel", ButtonStyle::Ghost);
                    if self.focus_cancel {
                        cancel.request_focus();
                        self.focus_cancel = false;
                        ui.ctx().request_repaint();
                    }
                    if cancel.clicked() {
                        answer = Some(HoldAnswer::Cancel);
                    }
                });
            });
        });

        if ui.input(|i| i.key_pressed(Key::Escape)) {
            answer = Some(HoldAnswer::Cancel);
        }
        if let Some(a) = answer {
            self.answer(a);
        }
    }
}
