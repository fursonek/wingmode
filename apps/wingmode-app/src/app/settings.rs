//! Dedicated spacious Settings window (`680×520` centered desktop window) with a clean
//! sidebar navigation: **AI & Models**, **Agent & Vision**, **Voice & App**, and **Privacy & Keys**.
//! Replaces the cramped floating command-bar dropdown for `Panel::Settings`.

use eframe::egui::{
    self, Align, CornerRadius, Id, Key, Layout, Margin, Pos2, Sense, Stroke, StrokeKind, Ui, vec2,
};
use wingmode_config::mask;

use super::{Panel, WingmodeApp, env_key};
use crate::settings::{EFFORTS, MODELS, PROVIDERS, SEES};
use crate::style::*;
use crate::tray;
use crate::widgets::*;

pub const SETTINGS_WIDTH: f32 = 680.0;
pub const SETTINGS_HEIGHT: f32 = 520.0;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsTab {
    #[default]
    Models,
    Agent,
    VoiceApp,
    Privacy,
}

impl SettingsTab {
    const ALL: [Self; 4] = [Self::Models, Self::Agent, Self::VoiceApp, Self::Privacy];

    fn label(self) -> &'static str {
        match self {
            Self::Models => "AI & Models",
            Self::Agent => "Agent & Vision",
            Self::VoiceApp => "Voice & App",
            Self::Privacy => "Privacy & Keys",
        }
    }
}

fn section_card(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(SURFACE_300)
        .stroke(Stroke::new(1.0, LINE))
        .corner_radius(CornerRadius::same(16))
        .inner_margin(Margin::symmetric(18, 15))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
}

fn setting_row(ui: &mut Ui, title: &str, hint: &str, control: impl FnOnce(&mut Ui)) {
    let total_w = ui.available_width();
    let text_w = (total_w - 116.0).max(160.0);
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(vec2(text_w, 0.0), Layout::top_down(Align::LEFT), |ui| {
            ui.set_max_width(text_w);
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.label(egui::RichText::new(title).font(sans_bold(13.5)).color(INK));
            ui.add(
                egui::Label::new(egui::RichText::new(hint).font(sans(12.0)).color(INK_MUTED))
                    .wrap(),
            );
        });
        ui.with_layout(Layout::right_to_left(Align::Center), control);
    });
}

fn draw_settings_mark(ui: &mut Ui) {
    let (mr, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
    let p = ui.painter();
    p.rect(
        mr,
        CornerRadius::same(7),
        alpha(INK, 0.08),
        Stroke::new(1.0, alpha(INK, 0.14)),
        StrokeKind::Inside,
    );
    let pad = 4.0;
    let s = (mr.width() - pad * 2.0) / 100.0;
    let pt = |x: f32, y: f32| Pos2::new(mr.left() + pad + x * s, mr.top() + pad + y * s);
    let lead = vec![
        pt(7.0, 7.0),
        pt(65.0, 30.2),
        pt(42.96, 42.96),
        pt(30.2, 65.0),
    ];
    let wing = vec![
        pt(35.0, 35.0),
        pt(93.0, 58.2),
        pt(70.96, 70.96),
        pt(58.2, 93.0),
    ];
    p.add(egui::Shape::convex_polygon(lead, INK, Stroke::NONE));
    p.add(egui::Shape::convex_polygon(
        wing.clone(),
        VOLT,
        Stroke::new(1.5, SURFACE_100),
    ));
    p.add(egui::Shape::convex_polygon(wing, VOLT, Stroke::NONE));
}

fn sidebar_item(ui: &mut Ui, label: &str, active: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hov = resp.hovered();
    let p = ui.painter();
    if active {
        p.rect_filled(rect, CornerRadius::same(10), alpha(INK, 0.10));
        p.rect_stroke(
            rect,
            CornerRadius::same(10),
            Stroke::new(1.0, alpha(INK, 0.14)),
            StrokeKind::Inside,
        );
        let bar = egui::Rect::from_min_size(
            Pos2::new(rect.left() + 3.0, rect.top() + 9.0),
            vec2(3.0, rect.height() - 18.0),
        );
        p.rect_filled(bar, CornerRadius::same(2), VOLT);
    } else if hov {
        p.rect_filled(rect, CornerRadius::same(10), alpha(INK, 0.05));
    }
    let font = if active { sans_bold(13.0) } else { sans(13.0) };
    let ink = if active || hov { INK } else { INK_MUTED };
    let g = ui.fonts_mut(|f| f.layout_no_wrap(label.into(), font, ink));
    p.galley(
        Pos2::new(rect.left() + 14.0, rect.center().y - g.size().y / 2.0),
        g,
        ink,
    );
    resp
}

impl WingmodeApp {
    /// Renders the full dedicated `Settings` window (replaces the command bar while open).
    pub(super) fn settings_window(&mut self, ui: &mut Ui) {
        let now = ui.input(|i| i.time);
        ui.set_width(SETTINGS_WIDTH);
        ui.set_height(SETTINGS_HEIGHT);

        let mut close = false;
        egui::Frame::new()
            .fill(SURFACE_200)
            .inner_margin(Margin::ZERO)
            .show(ui, |ui| {
                ui.set_width(SETTINGS_WIDTH);
                ui.set_height(SETTINGS_HEIGHT);

                // Clean draggable title bar.
                let bar_resp = egui::Frame::new()
                    .fill(SURFACE_100)
                    .inner_margin(Margin::symmetric(20, 0))
                    .show(ui, |ui| {
                        ui.set_height(48.0);
                        ui.set_width(ui.available_width());
                        ui.horizontal_centered(|ui| {
                            draw_settings_mark(ui);
                            ui.add_space(6.0);
                            ui.label(
                                egui::RichText::new("Wingmode Settings")
                                    .font(sans_bold(14.5))
                                    .color(INK),
                            );
                            ui.add_space(6.0);
                            readout(ui, &format!("· {}", self.settings.provider_choice().label));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if icon_button(ui, false, "Close (Esc)", draw_close).clicked() {
                                    close = true;
                                }
                            });
                        });
                    })
                    .response;
                if bar_resp
                    .interact(Sense::drag())
                    .drag_started_by(egui::PointerButton::Primary)
                {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }

                // Hairline separator under title bar.
                let sep = ui.available_rect_before_wrap();
                ui.painter()
                    .hline(sep.x_range(), sep.top(), Stroke::new(1.0, LINE));

                // Body: sidebar + scrollable content area.
                let body_h = (SETTINGS_HEIGHT - 49.0).max(200.0);
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    // Left sidebar navigation.
                    egui::Frame::new()
                        .fill(SURFACE_100)
                        .inner_margin(Margin::symmetric(12, 16))
                        .show(ui, |ui| {
                            ui.vertical(|ui| {
                                ui.set_width(154.0);
                                ui.set_height(body_h - 32.0);
                                ui.spacing_mut().item_spacing.y = 4.0;
                                for tab in SettingsTab::ALL {
                                    if sidebar_item(ui, tab.label(), self.settings_tab == tab)
                                        .clicked()
                                    {
                                        self.settings_tab = tab;
                                    }
                                }
                                ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                                    ui.spacing_mut().item_spacing.y = 6.0;
                                    if small_button(ui, "Quit Wingmode", ButtonStyle::Ghost)
                                        .clicked()
                                    {
                                        tray::QUITTING
                                            .store(true, std::sync::atomic::Ordering::SeqCst);
                                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                                    }
                                    if small_button(ui, "Show welcome", ButtonStyle::Ghost)
                                        .clicked()
                                    {
                                        self.welcome_step = 0;
                                        self.welcome_since = now;
                                        self.set_panel(now, Panel::Welcome);
                                    }
                                });
                            });
                        });

                    // Vertical divider between sidebar and content.
                    let vr = ui.available_rect_before_wrap();
                    ui.painter().vline(
                        vr.left(),
                        vr.top()..=(vr.top() + body_h),
                        Stroke::new(1.0, LINE),
                    );

                    // Main content pane.
                    let content_w = (SETTINGS_WIDTH - 179.0 - 48.0).max(320.0);
                    egui::Frame::new()
                        .inner_margin(Margin::symmetric(24, 20))
                        .show(ui, |ui| {
                            ui.vertical(|ui| {
                                ui.set_width(content_w);
                                ui.set_height(body_h - 40.0);
                                egui::ScrollArea::vertical()
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        ui.set_width(content_w);
                                        ui.spacing_mut().item_spacing.y = 14.0;
                                        match self.settings_tab {
                                            SettingsTab::Models => self.tab_models(ui),
                                            SettingsTab::Agent => self.tab_agent(ui),
                                            SettingsTab::VoiceApp => self.tab_voice_app(ui),
                                            SettingsTab::Privacy => self.tab_privacy(ui),
                                        }
                                    });
                            });
                        });
                });
            });

        if close {
            self.set_panel(now, Panel::None);
            self.focus_task = false;
            self.idle_pinned = false;
        }
    }

    fn tab_models(&mut self, ui: &mut Ui) {
        ui.label(
            egui::RichText::new("AI Provider & Models")
                .font(sans_bold(17.0))
                .color(INK),
        );
        section_card(ui, |ui| {
            section_caption(ui, "Provider", INK_MUTED);
            ui.add_space(6.0);
            let mut p = PROVIDERS
                .iter()
                .position(|pr| pr.id == self.settings.provider)
                .unwrap_or(0);
            let plabels: Vec<&str> = PROVIDERS.iter().map(|pr| pr.seg).collect();
            let ptips: Vec<&str> = PROVIDERS.iter().map(|pr| pr.label).collect();
            if segmented(ui, Id::unique("provider"), &plabels, &mut p, &ptips) {
                self.settings.provider = PROVIDERS[p].id.into();
                self.settings.save();
                self.reload_key();
            }
            ui.add_space(14.0);
            self.key_section(ui);
        });

        section_card(ui, |ui| {
            if self.settings.provider_choice().id == "claude" {
                ui.columns(2, |cols| {
                    section_caption(&mut cols[0], "Model", INK_MUTED);
                    cols[0].add_space(6.0);
                    let mut m = MODELS
                        .iter()
                        .position(|m| m.id == self.settings.model)
                        .unwrap_or(0);
                    let segs: Vec<&str> = MODELS.iter().map(|m| m.seg).collect();
                    let tips: Vec<&str> = MODELS.iter().map(|m| m.label).collect();
                    if segmented(&mut cols[0], Id::unique("model"), &segs, &mut m, &tips) {
                        self.settings.model = MODELS[m].id.into();
                        self.settings.save();
                    }
                    cols[0].add_space(4.0);
                    let price = MODELS[m].price;
                    readout(
                        &mut cols[0],
                        &format!("${:.2} / ${:.2} per M tokens", price.0, price.1),
                    );

                    section_caption(&mut cols[1], "Thinking Effort", INK_MUTED);
                    cols[1].add_space(6.0);
                    let mut e = EFFORTS
                        .iter()
                        .position(|e| *e == self.settings.effort)
                        .unwrap_or(0);
                    let labels: Vec<String> = EFFORTS.iter().map(|e| e.to_uppercase()).collect();
                    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
                    if segmented(&mut cols[1], Id::unique("effort"), &labels, &mut e, &[]) {
                        self.settings.effort = EFFORTS[e].into();
                        self.settings.save();
                    }
                    cols[1].add_space(4.0);
                    readout(
                        &mut cols[1],
                        match e {
                            0 => "Fastest for most tasks",
                            1 => "Balanced for complex UI",
                            _ => "Deepest for multi-app",
                        },
                    );
                });
            } else {
                let pr = self.settings.provider_choice();
                section_caption(ui, "Model ID", INK_MUTED);
                ui.add_space(4.0);
                let med = egui::TextEdit::singleline(&mut self.settings.custom_model)
                    .hint_text(egui::RichText::new(pr.default_model).color(INK_MUTED))
                    .font(mono(13.0))
                    .desired_width(ui.available_width());
                if field(ui, med).changed() {
                    self.settings.save();
                }
                if pr.id == "local" {
                    ui.add_space(10.0);
                    section_caption(ui, "Base URL", INK_MUTED);
                    ui.add_space(4.0);
                    let bed = egui::TextEdit::singleline(&mut self.settings.custom_base_url)
                        .hint_text(egui::RichText::new(pr.base_url).color(INK_MUTED))
                        .font(mono(13.0))
                        .desired_width(ui.available_width());
                    if field(ui, bed).changed() {
                        self.settings.save();
                    }
                    ui.add_space(4.0);
                    readout(ui, "Works with Ollama, LM Studio, llama-server, or vLLM.");
                }
            }
        });
    }

    fn tab_agent(&mut self, ui: &mut Ui) {
        ui.label(
            egui::RichText::new("Agent & Vision")
                .font(sans_bold(17.0))
                .color(INK),
        );
        section_card(ui, |ui| {
            section_caption(ui, "What Wingmode sees", INK_MUTED);
            ui.add_space(6.0);
            let mut s = SEES
                .iter()
                .position(|(v, ..)| *v == self.settings.sees)
                .unwrap_or(0);
            let labels: Vec<String> = SEES.iter().map(|(_, l, _)| l.to_uppercase()).collect();
            let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
            if segmented(ui, Id::unique("sees"), &labels, &mut s, &[]) {
                self.settings.sees = SEES[s].0.into();
                self.settings.save();
            }
            ui.add_space(6.0);
            readout(ui, SEES[s].2);
        });

        section_card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 14.0;
            setting_row(
                ui,
                "Quick actions (Reflex)",
                "Simple scrolls, shortcuts and obvious clicks run instantly without calling the model",
                |ui| {
                    if switch(ui, &mut self.settings.reflex).changed() {
                        self.settings.save();
                    }
                },
            );
            rule(ui);
            setting_row(
                ui,
                "Step limit",
                "Maximum steps before Wingmode stops and hands control back to you",
                |ui| {
                    ui.allocate_ui_with_layout(
                        vec2(96.0, 28.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            if stepper(ui, &mut self.settings.max_steps, 3..=40) {
                                self.settings.save();
                            }
                        },
                    );
                },
            );
        });
    }

    fn tab_voice_app(&mut self, ui: &mut Ui) {
        ui.label(
            egui::RichText::new("Voice & Desktop App")
                .font(sans_bold(17.0))
                .color(INK),
        );
        section_card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 14.0;
            setting_row(
                ui,
                "Voice sends itself",
                "Stop speaking and Wingmode starts right away; off lets you review text first",
                |ui| {
                    if switch(ui, &mut self.settings.voice_send).changed() {
                        self.settings.save();
                    }
                },
            );
            rule(ui);
            setting_row(
                ui,
                "Start with Windows",
                "Waits quietly in the system tray; press Ctrl+Space anytime",
                |ui| {
                    let mut on = self.starts_with_windows;
                    if switch(ui, &mut on).changed() {
                        match tray::set_autostart(on) {
                            Ok(()) => self.starts_with_windows = on,
                            Err(e) => self.key_note = Some((e, true)),
                        }
                    }
                },
            );
        });
        section_card(ui, |ui| {
            section_caption(ui, "Multi-monitor & Capture", INK_MUTED);
            ui.add_space(6.0);
            body(
                ui,
                "Wingmode automatically follows the monitor of your active window using DXGI Desktop Duplication with incremental dirty-rect reads and automatic GDI BitBlt fallback.",
            );
        });
    }

    fn tab_privacy(&mut self, ui: &mut Ui) {
        ui.label(
            egui::RichText::new("Privacy & Shortcuts")
                .font(sans_bold(17.0))
                .color(INK),
        );
        section_card(ui, |ui| {
            let prov_label = self.settings.provider_choice().label;
            section_caption(ui, "Where data goes", INK_MUTED);
            ui.add_space(6.0);
            body(
                ui,
                &format!(
                    "Screenshots and accessibility trees are sent only to {prov_label}. Visible password fields are masked before encoding, and the SQLite flight log stays strictly on this PC."
                ),
            );
        });
        section_card(ui, |ui| {
            section_caption(ui, "Keyboard shortcuts", INK_MUTED);
            ui.add_space(8.0);
            ui.spacing_mut().item_spacing.y = 8.0;
            for (k, d) in [
                ("Ctrl + Space", "Open / pin the Ask Wingmode bar"),
                ("Ctrl + M", "Start or stop local voice input"),
                ("Esc × 2", "Emergency stop from anywhere"),
                ("Ctrl + V", "Paste text into the Ask bar"),
            ] {
                ui.horizontal(|ui| {
                    ui.allocate_ui(vec2(120.0, 20.0), |ui| {
                        ui.label(egui::RichText::new(k).font(mono_bold(12.0)).color(ICE));
                    });
                    ui.label(egui::RichText::new(d).font(sans(12.5)).color(INK_MUTED));
                });
            }
        });
    }

    /// The active provider API key: paste, save, test, remove. Always allows testing `LOCAL`.
    pub(super) fn key_section(&mut self, ui: &mut Ui) {
        let pr = self.settings.provider_choice();
        let cap = if pr.needs_key {
            format!("{} API key", pr.label)
        } else {
            "API key (optional)".into()
        };
        section_caption(ui, &cap, INK_MUTED);
        ui.add_space(4.0);
        let testing = self.key_test.is_some();
        let can_test = self.key.is_some() || !pr.needs_key;
        ui.horizontal(|ui| {
            let hint = match &self.key {
                Some(k) => format!("Stored · {} · paste new", mask(k)),
                None if pr.id == "claude" && env_key() => "Using key from the environment".into(),
                None => pr.key_hint.into(),
            };
            let typed = !self.key_input.trim().is_empty();
            let right = if typed {
                78.0
            } else if self.key.is_some() {
                148.0
            } else if !pr.needs_key {
                78.0
            } else {
                0.0
            };
            let edit = egui::TextEdit::singleline(&mut self.key_input)
                .password(true)
                .hint_text(egui::RichText::new(hint).color(INK_MUTED))
                .font(mono(12.5))
                .desired_width((ui.available_width() - right).max(120.0));
            let r = field(ui, edit);
            if self.key.is_none()
                && pr.needs_key
                && !env_key()
                && self.key_input.is_empty()
                && !r.has_focus()
            {
                r.request_focus();
            }
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if typed {
                if button(ui, "Save", ButtonStyle::Primary).clicked() || enter {
                    self.save_key();
                }
            } else if can_test {
                if self.key.is_some()
                    && button(ui, "Remove", ButtonStyle::Ghost)
                        .on_hover_text("Delete the key from Windows Credential Manager")
                        .clicked()
                {
                    self.remove_key();
                }
                if button(
                    ui,
                    if testing { "Testing" } else { "Test" },
                    ButtonStyle::Secondary,
                )
                .on_hover_text("Verify connectivity with the active provider")
                .clicked()
                    && !testing
                {
                    self.test_key();
                }
            }
        });
        ui.add_space(4.0);
        let words = match &self.key_note {
            Some((n, bad)) => (n.as_str(), *bad),
            None => (
                if pr.needs_key {
                    "Kept in Windows Credential Manager, never written to a file."
                } else {
                    "No API key required for localhost endpoints."
                },
                false,
            ),
        };
        if testing {
            ui.horizontal(|ui| {
                spinner(ui, ICE);
                note(ui, words.0, words.1);
            });
        } else {
            note(ui, words.0, words.1);
        }
    }
}
