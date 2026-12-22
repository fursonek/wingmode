//! The history page: what Wingmode did, from the flight log on this PC.

use egui::{Align, Color32, CornerRadius, Id, Layout, Margin, Rect, Stroke, Ui, vec2};
use wingmode_core::Usage;
use wingmode_flightlog::{ActionRow, FlightDetail, FlightRow, Store};
use wingmode_models::catalog;

use super::settings::title;
use super::window::child;
use super::{WingmodeApp, demo};
use crate::model::dollars;
use crate::style::*;
use crate::widgets::*;

/// From this many flights on, a field finds one by its words.
const MANY: usize = 8;
/// Actions shown of one flight; Copy gives them all.
const ACTIONS: usize = 40;
/// Where the words of a row start.
const INDENT: f32 = 34.0;

#[derive(Default)]
pub struct Flights {
    pub rows: Vec<FlightRow>,
    pub open: Option<i64>,
    pub detail: Option<FlightDetail>,
    pub confirm_clear: bool,
    find: String,
    error: Option<String>,
}

/// How a flight ended, in a word or two.
fn outcome(row: &FlightRow) -> (&'static str, Sign) {
    if row.error.is_some() {
        return ("Failed", Sign::Bad);
    }
    // The words the flight log stores (`wingmode_agent::logbook::outcome_word`).
    match row.outcome.as_deref() {
        Some("preview") => ("Preview", Sign::Open),
        _ if !row.live => ("Preview", Sign::Open),
        Some("done") => ("Done", Sign::Good),
        Some("you took the controls") => ("You took over", Sign::Halt),
        Some("declined") => ("Cancelled", Sign::Halt),
        Some("step limit") => ("Step limit", Sign::Halt),
        Some("spending limit") => ("Cost limit", Sign::Halt),
        Some("stuck") => ("Got stuck", Sign::Bad),
        Some(o) if o.starts_with("err") || o.starts_with("fail") => ("Failed", Sign::Bad),
        Some(_) => ("Ended", Sign::Halt),
        None => ("Unfinished", Sign::Halt),
    }
}

enum Act {
    Open(i64),
    Again(String),
    Copy(String),
    AskClear,
    Clear,
    KeepAll,
}

impl WingmodeApp {
    pub(super) fn load_flights(&mut self) {
        match Store::open_default().and_then(|s| s.flights(80)) {
            Ok(rows) => {
                let mut seen = std::collections::HashSet::new();
                self.recents = rows
                    .iter()
                    .filter(|r| seen.insert(r.task.to_lowercase()))
                    .map(|r| r.task.clone())
                    .take(30)
                    .collect();
                self.flights.rows = rows;
                self.flights.error = None;
            }
            Err(e) => self.flights.error = Some(e.to_string()),
        }
    }

    fn open_flight(&mut self, id: i64) {
        if self.flights.open == Some(id) {
            self.flights.open = None;
            self.flights.detail = None;
        } else {
            self.show_flight(id);
        }
    }

    /// Unfolds this flight in the list.
    pub(super) fn show_flight(&mut self, id: i64) {
        self.flights.find.clear();
        self.flights.open = Some(id);
        self.flights.detail = if self.demo {
            demo::detail(&self.flights.rows, id)
        } else {
            Store::open_default()
                .and_then(|s| s.detail(id))
                .ok()
                .flatten()
        };
    }

    fn clear_flights(&mut self) {
        let cleared = if self.demo {
            Ok(0)
        } else {
            Store::open_default().and_then(|s| s.clear())
        };
        match cleared {
            Ok(_) => {
                self.flights = Flights::default();
                self.recents.clear();
            }
            Err(e) => self.flights.error = Some(e.to_string()),
        }
    }

    pub(super) fn flights_page(&mut self, ui: &mut Ui) {
        let keys = self.shortcut.label();
        let f = &mut self.flights;
        let mut act = None;
        let head = title(ui, "History").rect;
        if !f.rows.is_empty() && !f.confirm_clear {
            // Beside the title, which stands where it does on every page.
            let row = head
                .with_max_x(ui.max_rect().right() + BUTTON_PAD)
                .expand2(vec2(0.0, 8.0));
            let mut row = child(ui, row, Layout::right_to_left(Align::Center));
            if small_button(&mut row, "Clear", ButtonStyle::Ghost)
                .on_hover_text("Delete the whole history from this PC")
                .clicked()
            {
                act = Some(Act::AskClear);
            }
        }
        if let Some(e) = &f.error {
            note(ui, &format!("Could not read the flight log: {e}"), true);
        }
        if f.rows.is_empty() {
            nothing_yet(ui, &keys);
            return;
        }
        if f.confirm_clear {
            act = confirm_clear(ui, f.rows.len());
        } else if f.rows.len() >= MANY {
            let edit = egui::TextEdit::singleline(&mut f.find)
                .hint_text(egui::RichText::new("Find a flight").color(INK_MUTED))
                .font(sans(13.5))
                .desired_width(ui.available_width());
            field(ui, edit);
        }

        let find = f.find.trim().to_lowercase();
        let mut found = f
            .rows
            .iter()
            .filter(|r| {
                let has = |s: &str| s.to_lowercase().contains(&find);
                has(&r.task) || has(&r.answer)
            })
            .peekable();
        if found.peek().is_none() {
            body(ui, "No flight with these words.");
        } else {
            egui::Frame::new()
                .fill(SURFACE_300)
                .stroke(Stroke::new(1.0, LINE))
                .corner_radius(CornerRadius::same(16))
                .inner_margin(Margin::same(6))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 1.0;
                    for row in found {
                        let open = f.open == Some(row.id);
                        let id = Id::unique(("flight", row.id));
                        if list_row(ui, id, &row.task, open, |ui| flight_row(ui, row)).clicked() {
                            act = Some(Act::Open(row.id));
                        }
                        if open && let Some(d) = &f.detail {
                            act = act.take().or(details(ui, d));
                        }
                    }
                });
        }
        note(ui, "Stored on this PC only", false);

        match act {
            Some(Act::Open(id)) => self.open_flight(id),
            Some(Act::Again(task)) => {
                self.close_window();
                self.task = task.clone();
                self.typed = task;
                self.recall = None;
                self.open_typing();
            }
            Some(Act::Copy(text)) => ui.ctx().copy_text(text),
            Some(Act::AskClear) => self.flights.confirm_clear = true,
            Some(Act::KeepAll) => self.flights.confirm_clear = false,
            Some(Act::Clear) => self.clear_flights(),
            None => {}
        }
    }
}

fn nothing_yet(ui: &mut Ui, keys: &str) {
    super::settings::section_card(ui, |ui| {
        ui.label(
            egui::RichText::new("No flights yet")
                .font(sans_bold(15.0))
                .color(INK),
        );
        body(
            ui,
            "Press these keys in any app and say what to do. Every flight lands here, with each \
             step it took.",
        );
        ui.add_space(8.0);
        keycaps(ui, keys);
    });
}

fn confirm_clear(ui: &mut Ui, n: usize) -> Option<Act> {
    let mut act = None;
    super::settings::section_card(ui, |ui| {
        let what = match n {
            1 => "Delete this flight for good?".to_string(),
            n => format!("Delete all {n} flights for good?"),
        };
        ui.label(egui::RichText::new(what).font(sans_bold(14.0)).color(INK));
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if button(ui, "Delete them", ButtonStyle::Danger).clicked() {
                act = Some(Act::Clear);
            }
            if button(ui, "Keep them", ButtonStyle::Ghost).clicked() {
                act = Some(Act::KeepAll);
            }
        });
    });
    act
}

fn flight_row(ui: &mut Ui, row: &FlightRow) {
    let (word, end) = outcome(row);
    let mut about = vec![ago(row.started_ms)];
    match row.steps {
        0 => {}
        1 => about.push("1 step".into()),
        n => about.push(format!("{n} steps")),
    }
    if row.input_tokens > 0
        && let Some(p) = catalog::price_of(&row.model)
    {
        about.push(dollars(p.cost(Usage {
            input_tokens: row.input_tokens,
            output_tokens: row.output_tokens,
            cached_input_tokens: row.cached_tokens,
        })));
    }
    let model = catalog::name_of(&row.model);
    about.push(model.strip_prefix("Claude ").unwrap_or(model).to_string());
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        sign(ui, end);
        ui.add_space(INDENT - 10.0 - 22.0 + 10.0);
        // The words take what the outcome leaves.
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let ink = if end == Sign::Bad { DANGER } else { INK_MUTED };
            ui.label(egui::RichText::new(word).font(sans(12.5)).color(ink));
            ui.add_space(14.0);
            ui.with_layout(Layout::top_down(Align::LEFT), |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                one_line(ui, &row.task, sans(14.0), INK);
                one_line(ui, &about.join(" · "), sans(12.0), INK_MUTED);
            });
        });
    });
}

fn one_line(ui: &mut Ui, text: &str, font: egui::FontId, ink: Color32) {
    ui.add(egui::Label::new(egui::RichText::new(text).font(font).color(ink)).truncate());
}

/// What the person or the safety check had to say about an action.
fn aside(a: &ActionRow) -> Option<(&'static str, Color32)> {
    match a.verdict.as_str() {
        "approved" => Some(("You approved", OK)),
        "declined" => Some(("You said no", AMBER)),
        "refused" => Some(("Refused", DANGER)),
        _ if a.status == "skipped" => Some(("Skipped", INK_MUTED)),
        _ => None,
    }
}

/// What the action did. Old flights have only its line.
fn words(a: &ActionRow) -> &str {
    if a.deed.is_empty() { &a.line } else { &a.deed }
}

/// The whole flight as text, for the clipboard.
fn as_text(d: &FlightDetail) -> String {
    let mut text = format!("Wingmode flight #{}: {}\n", d.flight.id, d.flight.task);
    let mut last = None;
    for a in &d.actions {
        if a.waypoint != last {
            last = a.waypoint;
            if let Some(w) = d.waypoints.iter().find(|w| Some(w.n) == last) {
                text.push_str(&format!("{}. {}\n", w.n, w.text));
            }
        }
        text.push_str("  ");
        text.push_str(words(a));
        if let Some((words, _)) = aside(a) {
            text.push_str(&format!("  ({})", words.to_lowercase()));
        }
        text.push('\n');
    }
    if let Some(e) = &d.flight.error {
        text.push_str(&format!("Error: {e}\n"));
    }
    if !d.flight.answer.is_empty() {
        text.push_str(&format!("\n{}\n", d.flight.answer));
    }
    text
}

/// The open flight: its steps along a line, and what to do with it.
fn details(ui: &mut Ui, d: &FlightDetail) -> Option<Act> {
    let mut act = None;
    let margin = Margin {
        left: INDENT as i8 + 10,
        right: 10,
        top: 10,
        bottom: 14,
    };
    egui::Frame::new().inner_margin(margin).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 5.0;
        ui.spacing_mut().interact_size.y = 0.0;
        let answer = d.flight.answer.as_str();
        if !answer.is_empty() {
            // The text can be selected; the steps that led to it follow.
            let words = egui::RichText::new(answer)
                .font(sans(14.0))
                .line_height(Some(20.0))
                .color(INK);
            ui.add(egui::Label::new(words).selectable(true).wrap());
            ui.add_space(8.0);
        }
        let rail = ui.cursor().left() - INDENT + 11.0;
        let mut steps: Vec<Rect> = Vec::new();
        let mut last = None;
        for (i, a) in d.actions.iter().enumerate() {
            if i == ACTIONS {
                let more = d.actions.len() - ACTIONS;
                note(ui, &format!("and {more} more; Copy has them all"), false);
                break;
            }
            if a.waypoint != last {
                last = a.waypoint;
                if let Some(w) = d.waypoints.iter().find(|w| Some(w.n) == last) {
                    if i > 0 {
                        ui.add_space(6.0);
                    }
                    let words = egui::RichText::new(&w.text)
                        .font(sans_bold(13.0))
                        .color(INK);
                    steps.push(ui.label(words).rect);
                }
            }
            ui.horizontal(|ui| {
                let aside = aside(a);
                let room = if aside.is_some() { 100.0 } else { 0.0 };
                ui.scope(|ui| {
                    ui.set_max_width(ui.available_width() - room);
                    one_line(ui, words(a), sans(13.0), INK_MUTED);
                });
                if let Some((note, ink)) = aside {
                    ui.label(egui::RichText::new(note).font(sans(12.5)).color(ink));
                }
            });
        }
        if d.actions.is_empty() && answer.is_empty() {
            note(ui, "No actions ran in this flight.", false);
        }
        let end = ui.cursor().top() - 6.0;
        let p = ui.painter();
        for (i, step) in steps.iter().enumerate() {
            let c = egui::pos2(rail, step.center().y);
            let to = steps.get(i + 1).map_or(end, |s| s.center().y - 8.0);
            p.vline(
                rail,
                c.y + 8.0..=to.max(c.y + 8.0),
                Stroke::new(1.5, LINE_STRONG),
            );
            p.circle_stroke(c, 3.5, Stroke::new(1.8, ICE));
        }
        if let Some(e) = &d.flight.error {
            ui.add_space(3.0);
            note(ui, e, true);
        }
        ui.add_space(9.0);
        ui.horizontal(|ui| {
            if small_button(ui, "Fly again", ButtonStyle::Secondary)
                .on_hover_text("Put this task on the Island, to change it or send it")
                .clicked()
            {
                act = Some(Act::Again(d.flight.task.clone()));
            }
            if answer.is_empty() {
                if small_button(ui, "Copy", ButtonStyle::Ghost).clicked() {
                    act = Some(Act::Copy(as_text(d)));
                }
            } else {
                if small_button(ui, "Copy answer", ButtonStyle::Ghost).clicked() {
                    act = Some(Act::Copy(answer.to_string()));
                }
                if !d.actions.is_empty()
                    && small_button(ui, "Copy all", ButtonStyle::Ghost).clicked()
                {
                    act = Some(Act::Copy(as_text(d)));
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(end) = d.flight.ended_ms {
                    let secs = (end - d.flight.started_ms) as f32 / 1000.0;
                    note(ui, &format!("#{} · {secs:.1} s", d.flight.id), false);
                }
            });
        });
    });
    act
}
