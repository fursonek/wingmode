//! Settings, Model: who plans the flights, with which key, and how long it thinks.

use egui::{Align, Id, Key, Layout, Ui, vec2};
use wingmode_config::{Settings, mask};
use wingmode_core::{Error, Price, Result};
use wingmode_models::local::{self, Found};
use wingmode_models::{AnyProvider, KeyFrom, PROVIDERS, Served, Setup, answering, catalog};

use super::{section_card, setting_row, switch_row, title};
use crate::app::WingmodeApp;
use crate::style::*;
use crate::widgets::*;
use crate::work::Pending;

const EFFORTS: [&str; 3] = ["low", "medium", "high"];

#[derive(Default)]
pub struct ModelPage {
    /// A model id being typed, and the provider it is for.
    typed: Option<(String, String)>,
    /// Filters the model list when there are more than 5 models.
    search: String,
    /// The address asked for its models, and what it said.
    asked: Option<String>,
    asking: Option<Pending<Result<Vec<Served>>>>,
    installed: Option<Result<Vec<Served>>>,
    /// Other servers on this computer.
    finding: Option<Pending<Result<Vec<Found>>>>,
    others: Vec<Found>,
}

impl ModelPage {
    /// Made-up servers for `--demo settings-local` and, with one in use, `settings-local-used`.
    /// `address` is the one in the settings.
    pub fn pretend(&mut self, address: &str) {
        let model = |id: &str, sees| Served {
            id: id.into(),
            sees: Some(sees),
            alias_of: None,
        };
        self.asked = Some(address.into());
        if address.is_empty() {
            self.installed = Some(Err(Error::Other(
                "Nothing answers at http://localhost:11434/v1. Start Ollama (or your model server) and try again."
                    .into(),
            )));
            self.others = vec![Found {
                url: "http://127.0.0.1:8080/v1".into(),
                models: vec![model("nemochonk-nano-95b-a7b-compact", true)],
            }];
        } else {
            self.installed = Some(Ok(vec![model("hy4-flash-sq-64", false)]));
        }
    }
}

fn price(p: Option<Price>) -> String {
    match p {
        Some(p) => format!("${:.2} in · ${:.2} out", p.input, p.output),
        None => "on this PC".into(),
    }
}

/// The models a local server has.
async fn installed(settings: Settings) -> Result<Vec<Served>> {
    match Setup::new(&settings)?.connect()? {
        AnyProvider::OpenAiCompat(p) => p.list_models().await,
        AnyProvider::Claude(_) => Ok(Vec::new()),
    }
}

impl WingmodeApp {
    pub(super) fn model_page(&mut self, ui: &mut Ui) {
        title(ui, "Model");
        section_card(ui, |ui| {
            caption(ui, "Service");
            ui.add_space(6.0);
            self.provider_switch(ui);
            ui.add_space(14.0);
            self.key_section(ui);
        });
        section_card(ui, |ui| self.model_list(ui));
        section_card(ui, |ui| {
            self.effort_switch(ui);
            ui.add_space(12.0);
            rule(ui);
            ui.add_space(12.0);
            if switch_row(
                ui,
                "Local only",
                "Refuse every model on the internet, so nothing on your screen can leave this PC or your network",
                &mut self.settings.local_only,
            ) {
                self.save_settings();
            }
            if self.settings.local_only && !self.setup.as_ref().is_ok_and(Setup::is_local) {
                ui.add_space(8.0);
                note(
                    ui,
                    &format!(
                        "Flights will be refused while {} is the service. Pick Local above.",
                        self.service()
                    ),
                    true,
                );
            }
        });
    }

    pub(in crate::app) fn provider_switch(&mut self, ui: &mut Ui) {
        let mut p = PROVIDERS
            .iter()
            .position(|p| p.id == self.settings.provider)
            .unwrap_or(0);
        let segs: Vec<&str> = PROVIDERS.iter().map(|p| p.seg).collect();
        if segmented(ui, Id::unique("provider"), &segs, &mut p) {
            self.settings.provider = PROVIDERS[p].id.into();
            self.page.model.typed = None;
            self.page.model.search.clear();
            self.page.model.asked = None;
            self.page.model.installed = None;
            self.save_settings();
            self.forget_key_input();
        }
    }

    fn effort_switch(&mut self, ui: &mut Ui) {
        let mut i = EFFORTS
            .iter()
            .position(|e| *e == self.settings.effort)
            .unwrap_or(0);
        caption(ui, "How long it thinks");
        ui.add_space(6.0);
        let labels = ["Low", "Medium", "High"];
        if segmented(ui, Id::unique("effort"), &labels, &mut i) {
            self.settings.effort = EFFORTS[i].into();
            self.save_settings();
        }
        ui.add_space(4.0);
        let words = match i {
            0 => "Fastest; enough for most tasks",
            1 => "Slower; for crowded screens",
            _ => "Slowest; for long tasks across apps",
        };
        note(ui, words, false);
    }

    fn model_list(&mut self, ui: &mut Ui) {
        let info = catalog::provider(&self.settings.provider);
        let local = info.id == "local";
        let freellmapi = info.id == "freellmapi";
        let asks_server = local || freellmapi;
        let has_key = self
            .setup
            .as_ref()
            .is_ok_and(|s| s.key_from != KeyFrom::Nowhere);
        let mut chosen = self
            .settings
            .model()
            .map_or(info.default_model(), catalog::current)
            .to_string();
        // Only Ollama gets a model by being asked for it.
        let ollama = self
            .setup
            .as_ref()
            .is_ok_and(|s| catalog::is_ollama(&s.base_url));
        let offered = if freellmapi || (local && !ollama) {
            &[]
        } else {
            info.models
        };
        let mut blind = false;
        let mut pick = None;
        let mut listed = Vec::new();

        if asks_server {
            self.ask_server(ui, freellmapi);
            self.server_address(ui, freellmapi);
            ui.add_space(12.0);
        }
        caption(ui, "Model");
        ui.add_space(4.0);
        let server_count = if asks_server {
            self.page
                .model
                .installed
                .as_ref()
                .and_then(|r| r.as_ref().ok())
                .map_or(0, Vec::len)
        } else {
            0
        };
        let static_count = offered.len();
        let scrollable = server_count + static_count > 5;
        if scrollable {
            let search_edit = egui::TextEdit::singleline(&mut self.page.model.search)
                .hint_text(egui::RichText::new("Search models").color(INK_MUTED))
                .font(sans(12.5))
                .desired_width(ui.available_width());
            field(ui, search_edit);
            ui.add_space(6.0);
        }
        let query = if scrollable {
            self.page.model.search.trim().to_ascii_lowercase()
        } else {
            String::new()
        };
        let matches = |a: &str, b: &str, c: &str| {
            query.is_empty()
                || a.to_ascii_lowercase().contains(&query)
                || b.to_ascii_lowercase().contains(&query)
                || c.to_ascii_lowercase().contains(&query)
        };
        let mut show_rows = |ui: &mut Ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let mut shown = 0usize;
            if asks_server {
                match &self.page.model.installed {
                    Some(Ok(found)) if found.is_empty() && freellmapi => {
                        note(
                            ui,
                            "No ready vision-capable models returned by this server.",
                            false,
                        );
                    }
                    Some(Ok(found)) => {
                        if local && !ollama {
                            chosen = answering(found, &chosen).to_string();
                        }
                        for m in found.iter().filter(|m| m.alias_of.is_none()) {
                            listed.push(m.id.clone());
                            let on = m.id == chosen;
                            let text_only = m.sees == Some(false);
                            blind |= on && text_only;
                            if !matches(&m.id, "", "") {
                                continue;
                            }
                            let right = if text_only {
                                "text only"
                            } else if freellmapi {
                                "available"
                            } else {
                                "installed"
                            };
                            let row = Id::unique(("model", &m.id));
                            if choice_row(ui, row, on, &m.id, "", right).clicked() {
                                pick = Some(m.id.clone());
                            }
                            shown += 1;
                        }
                        if found.is_empty() && !ollama {
                            note(ui, "The server answers, but it has no model loaded.", true);
                        }
                        if freellmapi
                            && self.page.model.typed.is_none()
                            && !found.iter().any(|m| m.alias_of.is_none() && m.id == chosen)
                            && let Some(first) = found.iter().find(|m| m.alias_of.is_none())
                        {
                            pick = Some(first.id.clone());
                        }
                    }
                    Some(Err(_)) if freellmapi && !has_key => {
                        note(
                            ui,
                            "Save your API key above to load compatible models.",
                            false,
                        );
                    }
                    Some(Err(e)) => note(ui, &e.to_string(), true),
                    None if freellmapi && !has_key => {
                        note(
                            ui,
                            "Save your API key above to load compatible models.",
                            false,
                        );
                    }
                    None => {
                        ui.horizontal(|ui| {
                            spinner(ui, ICE);
                            note(ui, "Asking the server what it has…", false);
                        });
                    }
                }
            }
            for m in offered {
                if listed.iter().any(|l| l == m.id) {
                    continue;
                }
                listed.push(m.id.into());
                if !matches(m.id, m.name, m.note) {
                    continue;
                }
                let right = if local {
                    format!("ollama pull {}", m.id)
                } else {
                    price(m.price)
                };
                let row = Id::unique(("model", m.id));
                if choice_row(ui, row, m.id == chosen, m.name, m.note, &right).clicked() {
                    pick = Some(m.id.into());
                    if local {
                        // Not there yet: the command is what the person needs next.
                        ui.ctx().copy_text(right);
                        self.key_note = Some((
                            "Copied the command that downloads it. Paste it in a terminal.".into(),
                            false,
                        ));
                    }
                }
                shown += 1;
            }
            if !query.is_empty() && shown == 0 {
                note(ui, "No models match your search.", false);
            }
        };
        if scrollable {
            egui::ScrollArea::vertical()
                .id_salt("model-list-scroll")
                .max_height(220.0)
                .auto_shrink([false, true])
                .show(ui, |ui| show_rows(ui));
        } else {
            ui.scope(|ui| show_rows(ui));
        }

        if blind {
            ui.add_space(6.0);
            note(
                ui,
                "This model only reads text, and Wingmode has to show it your screen. Start one that reads pictures.",
                true,
            );
        }
        ui.add_space(10.0);
        // Any other id: a newer model, or one of one's own.
        let mut text = match &self.page.model.typed {
            Some((p, t)) if *p == self.settings.provider => t.clone(),
            _ if !listed.contains(&chosen) => chosen.clone(),
            _ => String::new(),
        };
        let edit = egui::TextEdit::singleline(&mut text)
            .hint_text(egui::RichText::new("Another model, by its id").color(INK_MUTED))
            .font(mono(12.5))
            .desired_width(ui.available_width());
        let r = field(ui, edit);
        if r.changed() {
            self.page.model.typed = Some((self.settings.provider.clone(), text.clone()));
        }
        if r.lost_focus() && self.page.model.typed.is_some() {
            pick = Some(text.trim().to_string());
        }
        if let Some(id) = pick {
            self.settings.set_model(&id);
            self.page.model.typed = None;
            self.save_settings();
        }
    }

    /// The address of the FreeLLMAPI router or local server.
    fn server_address(&mut self, ui: &mut Ui, freellmapi: bool) {
        caption(ui, "Server address");
        ui.add_space(4.0);
        let hint = if freellmapi {
            catalog::FREELLMAPI_URL
        } else {
            catalog::provider("local").base_url
        };
        let mut url = if freellmapi {
            self.settings.freellmapi_url.clone()
        } else {
            self.settings.local_url.clone()
        };
        let mut save = false;
        let mut retry = false;
        ui.horizontal(|ui| {
            let edit = egui::TextEdit::singleline(&mut url)
                .hint_text(egui::RichText::new(hint).color(INK_MUTED))
                .font(mono(12.5))
                .desired_width(ui.available_width() - 108.0);
            let r = field(ui, edit);
            if r.changed() {
                if freellmapi {
                    self.settings.freellmapi_url = url.clone();
                } else {
                    self.settings.local_url = url.clone();
                }
            }
            if r.lost_focus() {
                save = true;
            }
            let again = button(ui, "Look again", ButtonStyle::Secondary);
            if again.clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))) {
                retry = true;
            }
        });
        if save {
            self.save_settings();
        }
        if retry {
            self.page.model.asked = None;
        }
        ui.add_space(4.0);
        let help = if freellmapi {
            "Defaults to FreeLLMAPI (127.0.0.1:31415/v1). Only ready, vision-capable models are fetched"
        } else {
            "Ollama, LM Studio, Strata, PolyStrata, llama-server or vLLM"
        };
        note(ui, help, false);
        if !freellmapi {
            let mut take = None;
            for (i, f) in self.page.model.others.iter().enumerate() {
                ui.add_space(12.0);
                let what = format!("{} · {}", f.url, f.offers());
                setting_row(ui, "Another server is running", &what, |ui| {
                    if small_button(ui, "Use it", ButtonStyle::Secondary).clicked() {
                        take = Some(i);
                    }
                });
            }
            if let Some(i) = take {
                let f = self.page.model.others.swap_remove(i);
                let asked = self.settings.model().unwrap_or_default().to_string();
                self.settings.set_model(answering(&f.models, &asked));
                self.settings.local_url = f.url;
                self.save_settings();
            }
        }
    }

    /// Re-fetches the server's model list (for example after saving or removing a key).
    pub(in crate::app) fn refresh_models(&mut self) {
        self.page.model.asked = None;
    }

    /// Finds out which models the server has, once per address.
    fn ask_server(&mut self, ui: &Ui, freellmapi: bool) {
        let page = &mut self.page.model;
        if let Some(done) = page.asking.as_ref().and_then(Pending::take) {
            page.asking = None;
            page.installed = Some(done);
        }
        if let Some(done) = page.finding.as_ref().and_then(Pending::take) {
            page.finding = None;
            page.others = done.unwrap_or_default();
        }
        let has_key = self
            .setup
            .as_ref()
            .is_ok_and(|s| s.key_from != KeyFrom::Nowhere);
        if freellmapi && !has_key {
            return;
        }
        let key = if freellmapi {
            format!("freellmapi:{}", self.settings.freellmapi_url)
        } else {
            format!("local:{}", self.settings.local_url)
        };
        let typing = ui.memory(|m| m.focused().is_some());
        if page.asked.as_ref() != Some(&key) && page.asking.is_none() && !typing {
            page.asked = Some(key);
            page.installed = None;
            page.others.clear();
            if !freellmapi {
                let known = self
                    .setup
                    .as_ref()
                    .map_or_else(|_| String::new(), |s| s.base_url.clone());
                page.finding = Some(Pending::ask(ui.ctx(), move || async move {
                    Ok(local::find(&known).await)
                }));
            }
            let settings = self.settings.clone();
            page.asking = Some(Pending::ask(ui.ctx(), move || installed(settings)));
        }
    }

    /// The key of the chosen service: paste, save, test, remove.
    pub(in crate::app) fn key_section(&mut self, ui: &mut Ui) {
        let info = catalog::provider(&self.settings.provider);
        let (stored, from_env) = match &self.setup {
            Ok(s) => (
                s.key.clone().filter(|_| s.key_from == KeyFrom::Stored),
                s.key_from == KeyFrom::Environment,
            ),
            Err(_) => (None, false),
        };
        let signed_in = info.id == "claude" && self.signed_in == Some(true);
        let what = if info.needs_key {
            format!("{} API key", info.name)
        } else {
            "API key, if your server wants one".into()
        };
        caption(ui, &what);
        ui.add_space(4.0);
        let testing = self.key_test.is_some();
        let can_test = stored.is_some() || from_env || signed_in || !info.needs_key;
        ui.horizontal(|ui| {
            let hint = match &stored {
                Some(k) => format!("Stored · {} · paste a new one", mask(k)),
                None if from_env => "Using the key from the environment".into(),
                None if signed_in => "Signed in with ant auth login".into(),
                None if info.needs_key => format!("Paste your {} key", info.name),
                None => "Most local servers need none".into(),
            };
            let typed = !self.key_input.trim().is_empty();
            let right = match (typed, stored.is_some(), can_test) {
                (true, ..) => 78.0,
                (_, true, _) => 148.0,
                (.., true) => 78.0,
                _ => 0.0,
            };
            let edit = egui::TextEdit::singleline(&mut self.key_input)
                .password(true)
                .hint_text(egui::RichText::new(hint).color(INK_MUTED))
                .font(mono(12.5))
                .desired_width((ui.available_width() - right).max(120.0));
            let r = field(ui, edit);
            // Offer the key field once, as the panel opens; asking every frame would steal the
            // keyboard from the other fields.
            if !can_test
                && self.key_input.is_empty()
                && !r.has_focus()
                && ui.input(|i| i.time) - self.window_since < 0.3
            {
                r.request_focus();
            }
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if typed {
                if button(ui, "Save", ButtonStyle::Primary).clicked() || enter {
                    self.save_key(ui.ctx());
                }
            } else if can_test {
                if stored.is_some()
                    && button(ui, "Remove", ButtonStyle::Ghost)
                        .on_hover_text("Delete the key from Windows Credential Manager")
                        .clicked()
                {
                    self.remove_key();
                }
                let word = if testing { "Testing" } else { "Test" };
                if button(ui, word, ButtonStyle::Secondary)
                    .on_hover_text("One tiny request, to see that the key and the model work")
                    .clicked()
                    && !testing
                {
                    self.test_key(ui.ctx());
                }
            }
        });
        ui.add_space(4.0);
        ui.allocate_ui_with_layout(
            vec2(ui.available_width(), 0.0),
            Layout::left_to_right(Align::Center).with_main_wrap(true),
            |ui| {
                if testing {
                    spinner(ui, ICE);
                }
                match &self.key_note {
                    Some((n, bad)) => note(ui, n, *bad),
                    None if !can_test => {
                        note(ui, "Get one at", false);
                        ui.hyperlink_to(
                            egui::RichText::new(short_url(info.key_page))
                                .font(sans(12.5))
                                .color(ICE),
                            info.key_page,
                        );
                    }
                    None if info.needs_key => note(
                        ui,
                        "Kept in Windows Credential Manager, never written to a file.",
                        false,
                    ),
                    None => {}
                }
            },
        );
    }
}

fn short_url(url: &str) -> &str {
    url.trim_start_matches("https://").trim_end_matches('/')
}
