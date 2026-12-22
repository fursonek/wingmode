//! Settings, Safety: what waits for the person's OK, and what Wingmode never touches.

use egui::{Key, Ui, vec2};

use super::{section_card, switch_row, title};
use crate::app::WingmodeApp;
use crate::style::*;
use crate::widgets::*;
use wingmode_core::app_name;

#[derive(Default)]
pub struct SafetyPage {
    typed: String,
    /// Apps with a window open now, offered for the list.
    open_apps: Vec<String>,
}

impl SafetyPage {
    /// Lists the apps that have a window open.
    pub fn look_around(&mut self) {
        let mut apps: Vec<String> = wingmode_a11y::list_windows()
            .iter()
            .filter(|w| {
                !w.minor
                    && !matches!(
                        w.app.to_lowercase().as_str(),
                        "explorer.exe" | "applicationframehost.exe" | "wingmode-app.exe" | ""
                    )
            })
            .map(|w| app_name(&w.app))
            .collect();
        apps.sort();
        apps.dedup();
        self.open_apps = apps;
    }

    /// Made-up apps for `--demo settings-safety`.
    pub fn pretend(&mut self) {
        self.open_apps = ["Chrome", "Outlook", "Slack", "Spotify"]
            .map(Into::into)
            .into();
    }
}

impl WingmodeApp {
    pub(super) fn safety_page(&mut self, ui: &mut Ui) {
        title(ui, "Safety");
        section_card(ui, |ui| {
            caption(ui, "Never see, never touch");
            ui.add_space(6.0);
            body(
                ui,
                "An app, a word in a window title, or a site such as mybank.com. Wingmode does not act there, and blacks those windows out before a screenshot leaves this PC.",
            );
            ui.add_space(10.0);
            self.deny_editor(ui);
            ui.add_space(10.0);
            note(ui, "Password managers are always on the list", false);
        });

        section_card(ui, |ui| self.one_app(ui));

        section_card(ui, |ui| {
            if switch_row(
                ui,
                "Ask before every action",
                "Every click, key and line of text waits for your OK, not only the ones below",
                &mut self.settings.ask_always,
            ) {
                self.save_settings();
            }
        });

        section_card(ui, |ui| {
            caption(ui, "Always waits for your own press");
            ui.add_space(8.0);
            ui.spacing_mut().item_spacing.y = 7.0;
            for (what, words) in [
                ("Sending", "mail, messages, posts, forms"),
                ("Paying", "buying, ordering, subscribing, transferring"),
                ("Deleting", "files, mail, accounts, anything for good"),
                ("Running", "commands and installers"),
                ("Secrets", "typing into a password field"),
            ] {
                ui.horizontal(|ui| {
                    ui.allocate_ui(vec2(84.0, 18.0), |ui| {
                        ui.set_min_width(84.0);
                        ui.label(egui::RichText::new(what).font(sans_bold(13.0)).color(INK));
                    });
                    ui.label(egui::RichText::new(words).font(sans(13.0)).color(INK_MUTED));
                });
            }
            ui.add_space(4.0);
            note(ui, "No model, page or voice can approve for you", false);
        });
    }

    /// Flights kept in one app. Not saved: a limit from last week would only puzzle.
    fn one_app(&mut self, ui: &mut Ui) {
        caption(ui, "Stay in one app");
        ui.add_space(6.0);
        body(
            ui,
            "Flights see and touch only this app, and everything else is blacked out. It lasts until you take it off or quit Wingmode.",
        );
        ui.add_space(10.0);
        if let Some(app) = self.stay_in.clone() {
            if chip(ui, &app, true) {
                self.stay_in = None;
            }
        } else if self.page.safety.open_apps.is_empty() {
            note(ui, "No other app has a window open", false);
        } else {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                for a in self.page.safety.open_apps.iter().take(10) {
                    if chip(ui, a, false) {
                        self.stay_in = Some(a.clone());
                    }
                }
            });
        }
    }

    fn deny_editor(&mut self, ui: &mut Ui) {
        let mut add = None;
        let mut remove = None;
        ui.horizontal(|ui| {
            let edit = egui::TextEdit::singleline(&mut self.page.safety.typed)
                .hint_text(egui::RichText::new("Signal, payroll, mybank.com").color(INK_MUTED))
                .font(sans(13.5))
                .desired_width(ui.available_width() - 70.0);
            let r = field(ui, edit);
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if button(ui, "Add", ButtonStyle::Secondary).clicked() || enter {
                add = Some(std::mem::take(&mut self.page.safety.typed));
            }
        });
        if !self.settings.deny.is_empty() {
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                for (i, d) in self.settings.deny.iter().enumerate() {
                    if chip(ui, d, true) {
                        remove = Some(i);
                    }
                }
            });
        }
        let on_list =
            |deny: &[String], name: &str| deny.iter().any(|d| d.eq_ignore_ascii_case(name));
        let offered: Vec<&String> = self
            .page
            .safety
            .open_apps
            .iter()
            .filter(|a| !on_list(&self.settings.deny, a))
            .take(8)
            .collect();
        if !offered.is_empty() {
            ui.add_space(10.0);
            caption(ui, "Open now");
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                for a in offered {
                    if chip(ui, a, false) {
                        add = Some(a.clone());
                    }
                }
            });
        }
        if let Some(i) = remove {
            self.settings.deny.remove(i);
            self.save_settings();
        }
        if let Some(name) = add {
            // Several names at once, as the hint shows them.
            let before = self.settings.deny.len();
            for name in name.split(',').map(str::trim).filter(|n| !n.is_empty()) {
                if !on_list(&self.settings.deny, name) {
                    self.settings.deny.push(name.into());
                }
            }
            if self.settings.deny.len() > before {
                self.save_settings();
            }
        }
    }
}
