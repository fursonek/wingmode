//! The flight history, from the flight log on this PC.

use eframe::egui::{self, Align, Id, Layout, Ui};
use wingmode_flightlog::{FlightDetail, FlightRow};

use super::{Panel, WingmodeApp};
use crate::settings;
use crate::style::*;
use crate::widgets::*;

/// The outcome in one word, and its pin.
fn outcome(row: &FlightRow) -> (&'static str, Pin) {
    if row.error.is_some() {
        return ("failed", Pin::Failed);
    }
    // The words the flight log stores (`wingmode_agent::logbook::outcome_word`).
    match row.outcome.as_deref() {
        Some("preview") => ("preview", Pin::Next),
        _ if !row.live => ("preview", Pin::Next),
        Some("done") => ("done", Pin::Done),
        Some("you took the controls") => ("you took over", Pin::Done),
        Some("declined") => ("cancelled", Pin::Done),
        Some("step limit") => ("step limit", Pin::Done),
        Some(o) if o.starts_with("err") || o.starts_with("fail") => ("failed", Pin::Failed),
        Some(_) => ("ended", Pin::Done),
        None => ("unfinished", Pin::Next),
    }
}

fn model_short(id: &str) -> &str {
    settings::MODELS
        .iter()
        .find(|m| m.id == id)
        .map_or(id, |m| m.short)
}

enum Act {
    Open(i64),
    Again(String),
    Copy(String),
    AskClear,
    Clear,
    KeepAll,
    Close,
}

impl WingmodeApp {
    pub(super) fn history_panel(&mut self, ui: &mut Ui) {
        let now = ui.input(|i| i.time);
        let mut act = None;
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                heading(ui, "Flight history");
                ui.add_space(6.0);
                if !self.history.rows.is_empty() {
                    readout(ui, &format!("{} flights", self.history.rows.len()));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if icon_button(ui, false, "Close (Esc)", draw_close).clicked() {
                        act = Some(Act::Close);
                    }
                });
            });
            ui.add_space(8.0);

            if let Some(e) = &self.history.error {
                note(ui, &format!("Could not read the flight log: {e}"), true);
            }
            if self.history.rows.is_empty() {
                ui.add_space(14.0);
                ui.vertical_centered(|ui| {
                    ui.label(
                        egui::RichText::new("No flights yet")
                            .font(sans_bold(16.0))
                            .color(INK),
                    );
                    body(ui, "Tell Wingmode what to do. Every flight lands here.");
                });
                ui.add_space(14.0);
                return;
            }

            egui::ScrollArea::vertical()
                .max_height(260.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    for (i, row) in self.history.rows.iter().enumerate() {
                        let age = (now - self.panel_since) as f32 - (i.min(10) as f32) * 0.025;
                        let open = self.history.open == Some(row.id);
                        ui.scope(|ui| {
                            ui.multiply_opacity(arrival(ui, age, arrive()));
                            let r = list_row(ui, Id::unique(("flight", row.id)), open, |ui| {
                                flight_row(ui, row);
                            });
                            if r.clicked() {
                                act = Some(Act::Open(row.id));
                            }
                        });
                        if open
                            && let Some(d) = &self.history.detail
                            && let Some(a) = detail(ui, d)
                        {
                            act = Some(a);
                        }
                    }
                });
            ui.add_space(8.0);
            rule(ui);
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if self.history.confirm_clear {
                    let n = self.history.rows.len();
                    if button(
                        ui,
                        &format!("Clear {n} flights for good"),
                        ButtonStyle::Danger,
                    )
                    .clicked()
                    {
                        act = Some(Act::Clear);
                    }
                    if button(ui, "Keep them", ButtonStyle::Ghost).clicked() {
                        act = Some(Act::KeepAll);
                    }
                } else {
                    readout(ui, "Stored on this PC only");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if small_button(ui, "Clear history", ButtonStyle::Ghost).clicked() {
                            act = Some(Act::AskClear);
                        }
                    });
                }
            });
        });

        match act {
            Some(Act::Open(id)) => self.open_flight(id),
            Some(Act::Again(task)) => {
                self.task = task.clone();
                self.typed = task;
                self.recall = None;
                self.set_panel(now, Panel::None);
                self.focus_task = true;
            }
            Some(Act::Copy(text)) => ui.ctx().copy_text(text),
            Some(Act::AskClear) => self.history.confirm_clear = true,
            Some(Act::KeepAll) => self.history.confirm_clear = false,
            Some(Act::Clear) => self.clear_history(),
            Some(Act::Close) => {
                self.set_panel(now, Panel::None);
                self.focus_task = true;
            }
            None => {}
        }
    }
}

fn flight_row(ui: &mut Ui, row: &FlightRow) {
    let (word, kind) = outcome(row);
    ui.horizontal(|ui| {
        pin(ui, kind);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.set_width(ui.available_width() - 110.0);
            ui.add(
                egui::Label::new(egui::RichText::new(&row.task).font(sans(14.0)).color(INK))
                    .truncate(),
            );
            let mut parts = vec![ago(row.started_ms)];
            if row.steps > 0 {
                parts.push(format!(
                    "{} {}",
                    row.steps,
                    if row.steps == 1 { "step" } else { "steps" }
                ));
            }
            if let Some(c) = settings::cost(
                &row.model,
                row.input_tokens,
                row.cached_tokens,
                row.output_tokens,
            ) && row.input_tokens > 0
            {
                parts.push(format!("${c:.4}"));
            }
            parts.push(model_short(&row.model).to_string());
            readout(ui, &parts.join(" · "));
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let color = match kind {
                Pin::Failed => DANGER,
                Pin::Next => INK_MUTED,
                _ => INK,
            };
            ui.label(tracked(&word.to_uppercase(), mono_bold(10.5), color, 1.2));
        });
    });
}

/// The open flight: its waypoints and actions, and what to do with it.
fn detail(ui: &mut Ui, d: &FlightDetail) -> Option<Act> {
    let mut act = None;
    egui::Frame::new()
        .inner_margin(egui::Margin {
            left: 34,
            right: 10,
            top: 2,
            bottom: 10,
        })
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let mut text = format!("Wingmode flight #{}: {}\n", d.flight.id, d.flight.task);
            let mut shown = 0;
            let mut last_wp = None;
            for a in &d.actions {
                if a.waypoint != last_wp {
                    last_wp = a.waypoint;
                    if let Some(n) = a.waypoint
                        && let Some(w) = d.waypoints.iter().find(|w| w.n == n)
                    {
                        ui.add_space(3.0);
                        ui.label(
                            egui::RichText::new(format!("WP {:02}  {}", w.n, w.text))
                                .font(sans_bold(13.0))
                                .color(INK),
                        );
                        text.push_str(&format!("WP {:02} {}\n", w.n, w.text));
                    }
                }
                let mut line = a.line.clone();
                match a.verdict.as_str() {
                    "approved" => line.push_str("  · you approved"),
                    "declined" => line.push_str("  · you said no"),
                    "refused" => line.push_str("  · refused"),
                    _ => {}
                }
                if a.status == "skipped" {
                    line.push_str("  · skipped");
                }
                text.push_str(&format!("  {line}\n"));
                if shown < 40 {
                    ui.label(egui::RichText::new(line).font(mono(12.0)).color(INK_MUTED));
                }
                shown += 1;
            }
            if shown > 40 {
                readout(ui, &format!("and {} more", shown - 40));
            }
            if d.actions.is_empty() {
                readout(ui, "No actions ran in this flight.");
            }
            if let Some(e) = &d.flight.error {
                ui.add_space(3.0);
                note(ui, e, true);
                text.push_str(&format!("error: {e}\n"));
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if small_button(ui, "Fly again", ButtonStyle::Secondary)
                    .on_hover_text("Put this task back in the bar")
                    .clicked()
                {
                    act = Some(Act::Again(d.flight.task.clone()));
                }
                if small_button(ui, "Copy", ButtonStyle::Ghost).clicked() {
                    act = Some(Act::Copy(text.clone()));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if let Some(end) = d.flight.ended_ms {
                        let secs = (end - d.flight.started_ms) as f32 / 1000.0;
                        readout(ui, &format!("log #{} · {secs:.1} s", d.flight.id));
                    }
                });
            });
        });
    act
}
