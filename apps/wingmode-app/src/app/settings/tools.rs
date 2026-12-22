//! Settings, Tools: other programs' tools for flights, and Wingmode for other programs. Both
//! speak MCP.

use egui::{Align, CornerRadius, Id, Key, Layout, Margin, Stroke, Ui, vec2};
use wingmode_config::mcp::read_pasted;
use wingmode_core::{ToolInfo, escape_untrusted_text};
use wingmode_mcp::client::{State, Status};

use super::{section_card, title};
use crate::app::WingmodeApp;
use crate::style::*;
use crate::widgets::*;

#[derive(Default)]
pub struct ToolsPage {
    typed: String,
    /// What came of the last "Add".
    note: Option<(String, bool)>,
    /// The server whose tools are shown.
    open: Option<String>,
    /// Which program the card for other agents explains.
    program: usize,
    /// Where `wingmode.exe` is.
    exe: Option<String>,
    /// Made-up servers for `--demo settings-tools`.
    pretend: Vec<Status>,
}

/// What the person did to the list.
enum Change {
    Switch(String, bool),
    Remove(String),
    Restart(String),
    Trust {
        server: String,
        tool: String,
        on: bool,
    },
}

impl ToolsPage {
    pub fn pretend(&mut self) {
        let tool = |name: &str, about: &str, trusted| ToolInfo {
            name: name.into(),
            about: about.into(),
            args: String::new(),
            trusted,
        };
        self.pretend = vec![
            Status {
                name: "calendar".into(),
                state: State::Ready,
                tools: vec![
                    tool("calendar.list_events", "List the events of a day", true),
                    tool("calendar.create_event", "Put an event in a calendar", false),
                    tool("calendar.delete_event", "Delete an event for good", false),
                ],
            },
            Status {
                name: "linear".into(),
                state: State::Starting,
                tools: Vec::new(),
            },
            Status {
                name: "notes".into(),
                state: State::Failed("`npx` was not found. Is it installed?".into()),
                tools: Vec::new(),
            },
        ];
        self.open = Some("calendar".into());
    }
}

/// `wingmode.exe` is installed next to the app.
fn command_line_exe() -> String {
    std::env::current_exe()
        .ok()
        .map(|p| p.with_file_name("wingmode.exe"))
        .filter(|p| p.exists())
        .map_or_else(|| "wingmode".into(), |p| p.to_string_lossy().into_owned())
}

impl WingmodeApp {
    pub(super) fn tools_page(&mut self, ui: &mut Ui) {
        title(ui, "Tools");
        section_card(ui, |ui| {
            caption(ui, "Tools for Wingmode");
            ui.add_space(6.0);
            body(
                ui,
                "Add MCP servers and flights can use your calendar, notes or code directly, without clicking through an app. Each call waits for your OK until you let that tool run by itself.",
            );
            ui.add_space(10.0);
            self.add_server(ui);
            self.server_list(ui);
        });
        section_card(ui, |ui| self.other_agents(ui));
    }

    fn add_server(&mut self, ui: &mut Ui) {
        let mut add = false;
        ui.horizontal(|ui| {
            let edit = egui::TextEdit::singleline(&mut self.page.tools.typed)
                .hint_text(
                    egui::RichText::new("Paste a server's command, address or JSON")
                        .color(INK_MUTED),
                )
                .font(sans(13.5))
                .desired_width(ui.available_width() - 70.0);
            let r = field(ui, edit);
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            add = button(ui, "Add", ButtonStyle::Secondary).clicked() || enter;
        });
        if add {
            let typed = &mut self.page.tools.typed;
            self.page.tools.note = Some(match read_pasted(typed) {
                Ok(read) => {
                    typed.clear();
                    let names: Vec<_> = read.keys().cloned().collect();
                    self.page.tools.open = names.first().cloned();
                    self.settings.mcp_servers.extend(read);
                    self.save_settings();
                    (format!("Added {}.", names.join(", ")), false)
                }
                Err(e) => (e, true),
            });
        }
        ui.add_space(6.0);
        match &self.page.tools.note {
            Some((words, bad)) => note(ui, words, *bad),
            None => note(
                ui,
                "A server is a program that runs with your rights. Add only ones you trust.",
                false,
            ),
        }
    }

    fn server_list(&mut self, ui: &mut Ui) {
        let servers = if self.demo {
            self.page.tools.pretend.clone()
        } else {
            self.toolbox
                .as_ref()
                .map(|t| t.status())
                .unwrap_or_default()
        };
        let mut change = None;
        for s in &servers {
            ui.add_space(10.0);
            rule(ui);
            ui.add_space(10.0);
            self.server_row(ui, s, &mut change);
        }
        match change {
            None => {}
            Some(Change::Restart(name)) => {
                if let Some(t) = &self.toolbox {
                    t.restart(&name);
                }
            }
            Some(Change::Remove(name)) => {
                self.settings.mcp_servers.remove(&name);
                self.page.tools.note = Some((format!("Removed {name}."), false));
                self.save_settings();
            }
            Some(Change::Switch(name, on)) => {
                if let Some(s) = self.settings.mcp_servers.get_mut(&name) {
                    s.off = !on;
                }
                self.save_settings();
            }
            Some(Change::Trust { server, tool, on }) => {
                if let Some(s) = self.settings.mcp_servers.get_mut(&server) {
                    if on {
                        s.trusted.push(tool);
                    } else {
                        s.trusted.retain(|t| *t != tool);
                    }
                }
                self.save_settings();
            }
        }
    }

    fn server_row(&mut self, ui: &mut Ui, s: &Status, change: &mut Option<Change>) {
        let open = self.page.tools.open.as_deref() == Some(s.name.as_str());
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(&s.name)
                    .font(sans_bold(13.5))
                    .color(INK),
            );
            match &s.state {
                State::Off => note(ui, "off", false),
                State::Starting => {
                    spinner(ui, ICE);
                    note(ui, "starting", false);
                }
                State::Failed(_) => {
                    ui.label(
                        egui::RichText::new("not running")
                            .font(mono(11.0))
                            .color(DANGER),
                    );
                }
                State::Ready => {
                    let count = match s.tools.len() {
                        1 => "1 tool".into(),
                        n => format!("{n} tools"),
                    };
                    note(ui, &count, false);
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let mut on = s.state != State::Off;
                if switch(ui, &s.name, &mut on).changed() {
                    *change = Some(Change::Switch(s.name.clone(), on));
                }
                let word = if open { "Less" } else { "More" };
                if small_button(ui, word, ButtonStyle::Ghost).clicked() {
                    self.page.tools.open = (!open).then(|| s.name.clone());
                }
            });
        });
        if let State::Failed(why) = &s.state {
            note(ui, &escape_untrusted_text(why), true);
        }
        if !open {
            return;
        }
        if let Some(given) = self.settings.mcp_servers.get(&s.name) {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(given.line())
                        .font(mono(11.5))
                        .color(INK_MUTED),
                )
                .truncate(),
            )
            .on_hover_text(given.line());
        }
        if !s.tools.is_empty() {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                caption(ui, "Tools");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    caption(ui, "Runs without asking");
                });
            });
            ui.add_space(4.0);
        }
        for t in &s.tools {
            let name = t.name.split_once('.').map_or(t.name.as_str(), |(_, n)| n);
            ui.horizontal(|ui| {
                ui.set_height(26.0);
                let about = escape_untrusted_text(t.about.lines().next().unwrap_or_default());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let mut on = t.trusted;
                    if switch(ui, name, &mut on).changed() {
                        *change = Some(Change::Trust {
                            server: s.name.clone(),
                            tool: name.into(),
                            on,
                        });
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.label(egui::RichText::new(name).font(mono(12.0)).color(INK));
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(&about)
                                    .font(sans(12.0))
                                    .color(INK_MUTED),
                            )
                            .truncate(),
                        )
                        .on_hover_text(escape_untrusted_text(&t.about));
                    });
                });
            });
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if matches!(s.state, State::Failed(_))
                && small_button(ui, "Try again", ButtonStyle::Secondary).clicked()
            {
                *change = Some(Change::Restart(s.name.clone()));
            }
            if small_button(ui, "Remove", ButtonStyle::Secondary).clicked() {
                *change = Some(Change::Remove(s.name.clone()));
            }
        });
    }

    /// How another agent gets to use Wingmode.
    fn other_agents(&mut self, ui: &mut Ui) {
        caption(ui, "Wingmode for other agents");
        ui.add_space(6.0);
        body(
            ui,
            "Give Claude Code, Codex or another program eyes and hands on this PC. It asks to come in on your screen first, and the same things wait for your own press.",
        );
        ui.add_space(10.0);
        let page = &mut self.page.tools;
        let exe = page.exe.get_or_insert_with(command_line_exe);
        let all = wingmode_mcp::setup::all(exe);
        let names: Vec<&str> = all.iter().map(|s| s.name).collect();
        segmented(ui, Id::unique("other-agent"), &names, &mut page.program);
        let Some(s) = all.get(page.program) else {
            return;
        };
        ui.add_space(10.0);
        note(ui, &s.how, false);
        ui.add_space(4.0);
        egui::Frame::new()
            .fill(SURFACE_100)
            .stroke(Stroke::new(1.0, LINE))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(
                    egui::Label::new(egui::RichText::new(&s.text).font(mono(11.5)).color(INK))
                        .wrap(),
                );
            });
        ui.add_space(8.0);
        ui.allocate_ui(vec2(ui.available_width(), 28.0), |ui| {
            let copied = self.copied_at.is_some_and(|t| t.elapsed().as_secs() < 2);
            let word = if copied { "Copied" } else { "Copy" };
            if small_button(ui, word, ButtonStyle::Secondary).clicked() {
                ui.ctx().copy_text(s.text.clone());
                self.copied_at = Some(std::time::Instant::now());
            }
            if copied {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(500));
            }
        });
    }
}
