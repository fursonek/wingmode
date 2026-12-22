//! Settings, Privacy and Check-up: what leaves this computer, what stays, and whether it is
//! ready to fly.

use egui::{Align, Layout, Ui, vec2};
use wingmode_doctor::{Check, Kept, State, checks, human_size, leaves, stays};
use wingmode_models::Setup;

use super::{section_card, switch_row, title};
use crate::app::WingmodeApp;
use crate::style::*;
use crate::widgets::*;
use crate::work::Pending;

#[derive(Default)]
pub struct PrivacyPage {
    /// What is on the disk, counted when the page opens.
    kept: Option<Vec<Kept>>,
    note: Option<(String, bool)>,
}

#[derive(Default)]
pub struct CheckupPage {
    running: Option<Pending<Vec<Check>>>,
    done: Option<Vec<Check>>,
}

/// A name on the left and a sentence on the right.
fn line(ui: &mut Ui, name: &str, words: &str) {
    ui.horizontal_top(|ui| {
        ui.allocate_ui(vec2(100.0, 18.0), |ui| {
            ui.set_min_width(100.0);
            ui.label(egui::RichText::new(name).font(sans_bold(13.0)).color(INK));
        });
        ui.vertical(|ui| {
            ui.set_width(ui.available_width());
            ui.label(egui::RichText::new(words).font(sans(13.0)).color(INK_MUTED));
        });
    });
}

impl WingmodeApp {
    pub(super) fn privacy_page(&mut self, ui: &mut Ui) {
        title(ui, "Privacy");
        section_card(ui, |ui| {
            caption(ui, "Leaves this computer");
            ui.add_space(8.0);
            ui.spacing_mut().item_spacing.y = 8.0;
            for (name, words) in leaves(&self.settings, &self.setup) {
                line(ui, name, &words);
            }
        });
        let kept = self
            .page
            .privacy
            .kept
            .get_or_insert_with(|| stays(&self.settings));
        let mut open = None;
        section_card(ui, |ui| {
            caption(ui, "Stays on this computer");
            ui.add_space(8.0);
            ui.spacing_mut().item_spacing.y = 8.0;
            for k in kept.iter() {
                let there = k.path.as_ref().filter(|_| k.bytes > 0);
                ui.horizontal_top(|ui| {
                    let words = match &k.path {
                        Some(_) => {
                            // The number stays with its unit when the line wraps.
                            let size = human_size(k.bytes).replace(' ', "\u{a0}");
                            format!("{} · {size}", k.what)
                        }
                        None => k.what.clone(),
                    };
                    let room = if there.is_some() { 66.0 } else { 0.0 };
                    ui.allocate_ui(vec2(ui.available_width() - room, 18.0), |ui| {
                        line(ui, k.name, &words);
                    });
                    if let Some(p) = there {
                        ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
                            let words = egui::RichText::new("Show").font(sans(13.0)).color(ICE);
                            if ui.link(words).clicked() {
                                open = Some(p.clone());
                            }
                        });
                    }
                });
            }
        });
        if let Some(p) = open {
            show_in_explorer(&p);
        }
        section_card(ui, |ui| {
            if switch_row(
                ui,
                "Keep traces",
                "The screenshots and replies of the last 30 flights, on this PC, to find out why one went wrong",
                &mut self.settings.traces,
            ) {
                self.save_settings();
                self.page.privacy.kept = None;
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if small_button(ui, "Delete traces", ButtonStyle::Secondary).clicked() && !self.demo
                {
                    self.page.privacy.note = Some(match delete_traces() {
                        Ok(()) => ("Traces deleted.".into(), false),
                        Err(e) => (format!("Could not delete them all: {e}"), true),
                    });
                    self.page.privacy.kept = None;
                }
                match &self.page.privacy.note {
                    Some((words, bad)) => note(ui, words, *bad),
                    None => note(ui, "The flights themselves are cleared in History.", false),
                }
            });
        });
    }

    pub(super) fn checkup_page(&mut self, ui: &mut Ui) {
        title(ui, "Check-up");
        let page = &mut self.page.checkup;
        if let Some(done) = page.running.as_ref().and_then(Pending::take) {
            page.running = None;
            page.done = Some(done);
        }
        let busy = page.running.is_some();
        section_card(ui, |ui| {
            match &page.done {
                None => body(
                    ui,
                    "Looks at the screen, the open windows, your apps, the voice models and the key, and says what needs fixing. The key is tried with one tiny request.",
                ),
                Some(checks) => {
                    ui.spacing_mut().item_spacing.y = 9.0;
                    for c in checks {
                        ui.horizontal_top(|ui| {
                            let state = match c.state {
                                State::Good => Sign::Good,
                                State::Note => Sign::Open,
                                State::Bad => Sign::Bad,
                            };
                            sign(ui, state);
                            line(ui, c.name, &c.text);
                        });
                    }
                }
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let (word, style) = match (busy, page.done.is_some()) {
                    (true, _) => ("Checking", ButtonStyle::Secondary),
                    (_, true) => ("Check again", ButtonStyle::Secondary),
                    _ => ("Check this computer", ButtonStyle::Primary),
                };
                if button(ui, word, style).clicked() && !busy {
                    let settings = self.settings.clone();
                    page.running = Some(Pending::run(ui.ctx(), move || {
                        checks(&Setup::new(&settings), true)
                    }));
                }
                if busy {
                    spinner(ui, ICE);
                } else if let Some(checks) = &page.done {
                    match checks.iter().filter(|c| c.state == State::Bad).count() {
                        0 => note(ui, "Ready to fly.", false),
                        1 => note(ui, "One thing to fix.", true),
                        n => note(ui, &format!("{n} things to fix."), true),
                    }
                }
            });
        });
    }
}

/// Opens the folder a file or folder is in, with it selected.
fn show_in_explorer(path: &std::path::Path) {
    use std::os::windows::process::CommandExt;
    // Explorer wants its own quoting around the path only.
    let r = std::process::Command::new("explorer.exe")
        .raw_arg(format!("/select,\"{}\"", path.display()))
        .spawn();
    if let Err(e) = r {
        tracing::warn!("opening the folder: {e}");
    }
}

/// Deletes every kept trace.
fn delete_traces() -> std::io::Result<()> {
    match wingmode_agent::trace::root() {
        Some(root) if root.exists() => std::fs::remove_dir_all(root),
        _ => Ok(()),
    }
}
