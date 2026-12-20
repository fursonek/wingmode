//! The flight panel in Aero Liquid style: chapter beads instead of a raw terminal log,
//! one calm live whisper line, and an optional Trace toggle for raw actions.

use std::time::Instant;

use eframe::egui::{
    self, Align, Color32, CornerRadius, Layout, Pos2, Sense, Stroke, StrokeKind, vec2,
};

use super::{LOG_MAX_HEIGHT, WingmodeApp};
use crate::model::Fix;
use crate::settings;
use crate::style::*;
use crate::widgets::*;

/// One chapter bead pill: done (ice dot), active (glowing volt pill), or planned (outline).
fn chapter_bead(ui: &mut egui::Ui, text: &str, state: BeadState, tip: Option<&str>) {
    let font = if state == BeadState::Now {
        sans_bold(12.0)
    } else {
        sans(12.0)
    };
    let ink = match state {
        BeadState::Done => INK,
        BeadState::Now => Color32::from_rgb(236, 252, 203),
        BeadState::Next => INK_MUTED,
    };
    let galley = ui.fonts_mut(|f| f.layout_no_wrap(text.into(), font, ink));
    let w = 10.0 + 6.0 + 6.0 + galley.size().x + 11.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 25.0), Sense::hover());
    let (fill, border, dot) = match state {
        BeadState::Done => (SURFACE_300, LINE, ICE),
        BeadState::Now => (alpha(VOLT, 0.14), alpha(VOLT, 0.44), VOLT),
        BeadState::Next => (Color32::TRANSPARENT, LINE_STRONG, INK_MUTED),
    };
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(255), fill);
    p.rect_stroke(
        rect,
        CornerRadius::same(255),
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );
    let dot_c = Pos2::new(rect.left() + 10.0 + 3.0, rect.center().y);
    if state == BeadState::Now {
        let t = ui.input(|i| i.time) as f32;
        let a = if reduced() {
            1.0
        } else {
            0.45 + 0.55 * (t * std::f32::consts::TAU / 1.4).cos().abs()
        };
        p.circle_filled(dot_c, 5.0, alpha(VOLT, 0.22 * a));
        p.circle_filled(dot_c, 2.8, alpha(VOLT, a));
        if !reduced() {
            ui.ctx().request_repaint();
        }
    } else {
        p.circle_filled(dot_c, 2.6, dot);
    }
    p.galley(
        Pos2::new(
            rect.left() + 10.0 + 6.0 + 6.0,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        ink,
    );
    if let Some(t) = tip {
        resp.on_hover_text(t);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BeadState {
    Done,
    Now,
    Next,
}

impl WingmodeApp {
    pub(super) fn log_panel(&mut self, ui: &mut egui::Ui) {
        let mut fix = None;
        let mut copy = false;
        let mut new_task = false;
        let flying = self.flying();
        let live = self.log.live;

        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());

            // Row 1: Chapter beads (compact, human-readable progress).
            let n = self.log.waypoints.len();
            if n > 0 {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                    for (i, w) in self.log.waypoints.iter().enumerate() {
                        let is_now = i + 1 == n && flying;
                        let st = if !live {
                            BeadState::Next
                        } else if is_now {
                            BeadState::Now
                        } else {
                            BeadState::Done
                        };
                        let tip = live.then(|| {
                            let secs = w.took.unwrap_or_else(|| w.started.elapsed().as_secs_f32());
                            format!("{secs:.1} s")
                        });
                        chapter_bead(ui, &w.text, st, tip.as_deref());
                    }
                });
                ui.add_space(10.0);
            } else if flying {
                ui.horizontal(|ui| {
                    spinner(ui, VOLT);
                    ui.label(
                        egui::RichText::new("Looking at the screen…")
                            .font(sans(13.0))
                            .color(INK_MUTED),
                    );
                });
                ui.add_space(8.0);
            }

            // Row 2: One calm live whisper card + tabular telemetry.
            egui::Frame::new()
                .fill(SURFACE_300)
                .stroke(Stroke::new(1.0, LINE))
                .corner_radius(CornerRadius::same(14))
                .inner_margin(egui::Margin::symmetric(13, 10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if let Some(e) = self.log.ending.clone() {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(&e.text)
                                    .font(sans_bold(13.0))
                                    .color(if e.bad { DANGER } else { INK }),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                readout(ui, &self.compact_readout());
                            });
                        });
                        if let Some(said) = self.log.said.last() {
                            ui.add_space(3.0);
                            ui.label(
                                egui::RichText::new(&said.text)
                                    .font(sans(12.5))
                                    .color(INK_MUTED),
                            );
                        }
                    } else if flying {
                        let whisper = self
                            .log
                            .waypoints
                            .last()
                            .and_then(|w| w.actions.last())
                            .map(|a| a.text.clone())
                            .or_else(|| {
                                self.log
                                    .waypoints
                                    .last()
                                    .map(|w| format!("Working on “{}”", w.text))
                            })
                            .unwrap_or_else(|| "Preparing next move…".into());
                        ui.horizontal(|ui| {
                            spinner(ui, if self.hold.is_some() { ICE } else { VOLT });
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(whisper).font(sans(12.5)).color(INK),
                                )
                                .truncate(),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                readout(ui, &self.compact_readout());
                            });
                        });
                        ui.ctx()
                            .request_repaint_after(std::time::Duration::from_millis(250));
                    }
                });

            // Optional raw Trace drawer (collapsed by default).
            if self.show_trace {
                ui.add_space(8.0);
                egui::Frame::new()
                    .fill(SURFACE_100)
                    .stroke(Stroke::new(1.0, LINE))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(egui::Margin::symmetric(12, 9))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        egui::ScrollArea::vertical()
                            .max_height((LOG_MAX_HEIGHT * 0.72).max(120.0))
                            .stick_to_bottom(true)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.y = 3.0;
                                self.trace_rows(ui);
                            });
                    });
            }

            // Row 3: Minimal action pills + quiet Trace toggle.
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if let Some(e) = self.log.ending.clone() {
                    match e.fix {
                        Some(Fix::RunLive) => {
                            if small_button(ui, "Run it", ButtonStyle::Primary)
                                .on_hover_text("Switch to Fly and let Wingmode do this")
                                .clicked()
                            {
                                fix = Some(Fix::RunLive);
                            }
                        }
                        Some(Fix::OpenSettings) => {
                            if small_button(ui, "Open settings", ButtonStyle::Primary).clicked() {
                                fix = Some(Fix::OpenSettings);
                            }
                        }
                        Some(Fix::TryAgain) => {
                            if small_button(ui, "Try again", ButtonStyle::Secondary).clicked() {
                                fix = Some(Fix::TryAgain);
                            }
                        }
                        None => {
                            if small_button(ui, "New task", ButtonStyle::Secondary).clicked() {
                                new_task = true;
                            }
                        }
                    }
                }
                let trace_label = if self.show_trace {
                    "Hide trace"
                } else {
                    "Trace"
                };
                if small_button(
                    ui,
                    trace_label,
                    if self.show_trace {
                        ButtonStyle::Secondary
                    } else {
                        ButtonStyle::Ghost
                    },
                )
                .clicked()
                {
                    self.show_trace = !self.show_trace;
                }
                let copied = self
                    .copied_at
                    .is_some_and(|t| t.elapsed().as_secs_f32() < 1.6);
                if copied {
                    ui.ctx().request_repaint();
                }
                if small_button(
                    ui,
                    if copied { "Copied" } else { "Copy" },
                    ButtonStyle::Ghost,
                )
                .clicked()
                {
                    copy = true;
                }
                if !self.log.model.is_empty() {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        readout(ui, &self.log.model);
                    });
                }
            });
        });

        let ctx = ui.ctx().clone();
        if let Some(f) = fix {
            self.apply_fix(&ctx, f);
        }
        if copy {
            ctx.copy_text(self.log.to_text());
            self.copied_at = Some(Instant::now());
        }
        if new_task {
            self.task.clear();
            self.typed.clear();
            let now = ctx.input(|i| i.time);
            self.set_panel(now, super::Panel::None);
            self.focus_task = true;
        }
    }

    fn compact_readout(&self) -> String {
        let u = &self.log.usage;
        let mut parts = Vec::new();
        if self.flying() && self.log.max_steps > 0 && self.log.step > 0 {
            parts.push(format!("{}/{}", self.log.step, self.log.max_steps));
        }
        if let Some(t) = self.log.seconds() {
            parts.push(format!("{t:.1}s"));
        }
        if u.input_tokens > 0
            && let Some(c) = settings::cost(
                &self.log.model,
                u.input_tokens,
                u.cached_input_tokens,
                u.output_tokens,
            )
        {
            parts.push(format!("${c:.4}"));
        }
        parts.join(" · ")
    }

    fn trace_rows(&self, ui: &mut egui::Ui) {
        if !self.log.loose.is_empty() {
            for a in &self.log.loose {
                let op = arrival(ui, a.at.elapsed().as_secs_f32(), arrive());
                ui.scope(|ui| {
                    ui.multiply_opacity(op);
                    ui.label(
                        egui::RichText::new(&a.text)
                            .font(mono(11.5))
                            .color(INK_MUTED),
                    );
                });
            }
        }
        for w in &self.log.waypoints {
            ui.label(
                egui::RichText::new(format!("WP {:02} · {}", w.n, w.text))
                    .font(mono_bold(11.0))
                    .color(ICE),
            );
            for a in &w.actions {
                let op = arrival(ui, a.at.elapsed().as_secs_f32(), arrive());
                ui.scope(|ui| {
                    ui.multiply_opacity(op);
                    ui.label(
                        egui::RichText::new(format!("  {}", a.text))
                            .font(mono(11.5))
                            .color(INK_MUTED),
                    );
                });
            }
        }
    }
}
