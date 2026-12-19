//! The flight log: waypoints with pins, their actions, what Wingmode said, and how it ended.

use std::time::Instant;

use eframe::egui::{self, Align, Layout, Pos2, Stroke, vec2};

use super::{LOG_MAX_HEIGHT, WingmodeApp};
use crate::model::Fix;
use crate::settings;
use crate::style::*;
use crate::widgets::*;

/// How a row arrives: fade in and slide 8 px from the left.
fn arriving(ui: &mut egui::Ui, at: Instant, add: impl FnOnce(&mut egui::Ui)) {
    let age = if at > Instant::now() {
        -(at - Instant::now()).as_secs_f32()
    } else {
        at.elapsed().as_secs_f32()
    };
    let t = arrival(ui, age.max(0.0), arrive());
    if age < 0.0 {
        ui.ctx().request_repaint();
    }
    let t = if age < 0.0 { 0.0 } else { t };
    ui.horizontal(|ui| {
        ui.add_space((1.0 - t) * 8.0);
        ui.vertical(|ui| {
            ui.multiply_opacity(t);
            add(ui);
        });
    });
}

impl WingmodeApp {
    pub(super) fn log_panel(&mut self, ui: &mut egui::Ui) {
        let mut fix = None;
        let mut copy = false;
        let mut new_task = false;
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                if self.flying() {
                    section_caption(ui, "Flight log", INK_MUTED);
                } else if self.log.live {
                    badge(ui, BadgeKind::You);
                } else {
                    section_caption(ui, "Preview · nothing touched", ICE);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let mut parts = Vec::new();
                    if !self.log.model.is_empty() {
                        parts.push(self.log.model.clone());
                    }
                    if self.log.step > 0 && self.log.live {
                        parts.push(match self.log.max_steps {
                            0 => format!("step {}", self.log.step),
                            m => format!("step {} of {m}", self.log.step),
                        });
                    }
                    readout(ui, &parts.join(" · "));
                });
            });
            ui.add_space(8.0);

            egui::ScrollArea::vertical()
                .max_height(LOG_MAX_HEIGHT)
                .stick_to_bottom(true)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.spacing_mut().interact_size.y = 20.0;
                    ui.spacing_mut().item_spacing.y = 3.0;
                    self.log_rows(ui);
                });

            ui.add_space(8.0);
            rule(ui);
            ui.add_space(10.0);
            if let Some(e) = self.log.ending.clone() {
                ui.label(
                    egui::RichText::new(&e.text)
                        .font(sans(15.0))
                        .color(if e.bad { DANGER } else { INK }),
                );
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    match e.fix {
                        Some(Fix::RunLive) => {
                            if button(ui, "Run it", ButtonStyle::Primary)
                                .on_hover_text("Switch to Fly and let Wingmode do this")
                                .clicked()
                            {
                                fix = Some(Fix::RunLive);
                            }
                        }
                        Some(Fix::OpenSettings) => {
                            if button(ui, "Open settings", ButtonStyle::Primary).clicked() {
                                fix = Some(Fix::OpenSettings);
                            }
                        }
                        Some(Fix::TryAgain) => {
                            if button(ui, "Try again", ButtonStyle::Secondary).clicked() {
                                fix = Some(Fix::TryAgain);
                            }
                        }
                        None => {
                            if button(ui, "New task", ButtonStyle::Secondary).clicked() {
                                new_task = true;
                            }
                        }
                    }
                    let copied = self
                        .copied_at
                        .is_some_and(|t| t.elapsed().as_secs_f32() < 1.6);
                    if copied {
                        ui.ctx().request_repaint();
                    }
                    if button(
                        ui,
                        if copied { "Copied" } else { "Copy log" },
                        ButtonStyle::Ghost,
                    )
                    .clicked()
                    {
                        copy = true;
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        readout(ui, &self.footer_readout());
                    });
                });
            } else if self.flying() {
                ui.horizontal(|ui| {
                    spinner(ui, if self.hold.is_some() { ICE } else { VOLT });
                    let what = if self.log.step == 0 || self.log.waypoints.is_empty() {
                        "Reading the screen".to_string()
                    } else {
                        let w = self
                            .log
                            .waypoints
                            .last()
                            .map(|w| w.text.as_str())
                            .unwrap_or("");
                        format!("Flying to “{w}”")
                    };
                    ui.label(egui::RichText::new(what).font(sans(14.0)).color(INK_MUTED));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        readout(ui, &self.footer_readout());
                    });
                });
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(250));
            }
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

    fn footer_readout(&self) -> String {
        let u = &self.log.usage;
        let mut parts = Vec::new();
        if let Some(id) = self.log.log_id {
            parts.push(format!("log #{id}"));
        }
        if let Some(t) = self.log.seconds() {
            parts.push(format!("{t:.1} s"));
        }
        if u.input_tokens > 0 {
            parts.push(format!(
                "{:.1}k tokens",
                (u.input_tokens + u.output_tokens) as f64 / 1000.0
            ));
            if let Some(c) = settings::cost(
                &self.log.model,
                u.input_tokens,
                u.cached_input_tokens,
                u.output_tokens,
            ) {
                parts.push(format!("${c:.4}"));
            }
        }
        parts.join(" · ")
    }

    fn log_rows(&self, ui: &mut egui::Ui) {
        let live = self.log.live;
        if !self.log.loose.is_empty() {
            let title = if live {
                "Before the first waypoint"
            } else {
                "Wingmode would do this first"
            };
            ui.label(egui::RichText::new(title).font(sans_bold(14.0)));
            for a in &self.log.loose {
                arriving(ui, a.at, |ui| {
                    ui.horizontal(|ui| {
                        ui.add_space(22.0);
                        ui.label(
                            egui::RichText::new(&a.text)
                                .font(mono(12.5))
                                .color(INK_MUTED),
                        );
                    });
                });
            }
            ui.add_space(6.0);
        }

        let n = self.log.waypoints.len();
        let mut prev_pin: Option<Pos2> = None;
        for (i, w) in self.log.waypoints.iter().enumerate() {
            let now = i + 1 == n && self.flying();
            let kind = if !live {
                Pin::Next
            } else if now {
                Pin::Now
            } else {
                Pin::Done
            };
            if i > 0 {
                ui.add_space(6.0);
            }
            let mut center = Pos2::ZERO;
            arriving(ui, w.started, |ui| {
                ui.horizontal(|ui| {
                    let r = pin(ui, kind);
                    center = r.center();
                    ui.label(tracked(
                        &format!("WP {:02}", w.n),
                        mono_bold(12.0),
                        if now { VOLT } else { INK_MUTED },
                        0.0,
                    ));
                    ui.label(
                        egui::RichText::new(&w.text)
                            .font(if now { sans_bold(14.0) } else { sans(14.0) })
                            .color(INK),
                    );
                    if live {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let t = w.took.unwrap_or_else(|| w.started.elapsed().as_secs_f32());
                            readout(ui, &format!("{t:.1} s"));
                        });
                    }
                });
            });
            // The dotted flight path between waypoints: ice behind, dashed ahead.
            if let Some(p0) = prev_pin {
                let mut y = p0.y + 9.0;
                let color = if live { alpha(ICE, 0.6) } else { LINE_STRONG };
                while y < center.y - 8.0 {
                    ui.painter().circle_filled(Pos2::new(p0.x, y), 1.2, color);
                    y += 5.0;
                }
            }
            prev_pin = Some(center);
            for a in &w.actions {
                arriving(ui, a.at, |ui| {
                    ui.horizontal(|ui| {
                        ui.add_space(22.0);
                        ui.label(
                            egui::RichText::new(&a.text)
                                .font(mono(12.0))
                                .color(INK_MUTED),
                        );
                    });
                });
            }
        }
        if n == 0 && self.log.loose.is_empty() && self.flying() {
            // A placeholder waypoint, ahead of us.
            ui.horizontal(|ui| {
                pin(ui, Pin::Next);
                readout(ui, "Looking at the screen and planning the first waypoint");
            });
        }
        for s in &self.log.said {
            ui.add_space(4.0);
            arriving(ui, s.at, |ui| {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(14.0, 18.0), egui::Sense::hover());
                    ui.painter().line_segment(
                        [
                            r.center_top() + vec2(0.0, 3.0),
                            r.center_bottom() - vec2(0.0, 3.0),
                        ],
                        Stroke::new(2.0, ICE),
                    );
                    ui.label(egui::RichText::new(&s.text).font(sans(14.0)).color(ICE));
                });
            });
        }
    }
}
