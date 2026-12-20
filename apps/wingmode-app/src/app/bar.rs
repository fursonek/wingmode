//! The floating bar: shrinks into a minimal capsule when listening or flying, expands cleanly
//! for typing and panels.

use eframe::egui::{
    self, Align, Color32, Id, Key, Layout, Margin, Modifiers, Pos2, Rect, Sense, vec2,
};

use super::{Panel, WingmodeApp};
use crate::style::*;
use crate::widgets::*;

const TASK_ID: &str = "task-field";

impl WingmodeApp {
    /// True when the bar should collapse into a compact floating capsule.
    pub(super) fn compact_pill(&self) -> bool {
        self.panel == Panel::None
            && self.hold.is_none()
            && (self.voice.listening() || self.voice.transcribing() || self.flying())
    }

    pub(super) fn command_bar(&mut self, ui: &mut egui::Ui) {
        let now = ui.input(|i| i.time);
        let ctrl_m = ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::M));
        let enter =
            self.voice.listening() && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
        if (ctrl_m || enter) && self.hold.is_none() {
            let ctx = ui.ctx().clone();
            self.toggle_voice(&ctx);
        }

        if self.compact_pill() {
            if self.voice.listening() || self.voice.transcribing() {
                self.listening_pill(ui);
            } else {
                self.flying_pill(ui, now);
            }
            return;
        }

        let frame = egui::Frame::new().inner_margin(Margin::symmetric(11, 0));
        frame.show(ui, |ui| {
            ui.set_height(super::BAR_HEIGHT);
            ui.set_width(ui.available_width());
            ui.horizontal_centered(|ui| {
                self.mark(ui, 20.0, self.voice.listening());
                ui.add_space(4.0);

                let flying = self.flying();
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let open = self.panel == Panel::Settings;
                    if icon_button(ui, open, "Settings", draw_settings).clicked() {
                        let p = if open { Panel::None } else { Panel::Settings };
                        self.set_panel(now, p);
                    }
                    if flying {
                        if stop_circle(ui, "Stop (Esc twice, anywhere)").clicked() {
                            self.stop_flight();
                        }
                        ui.add_space(2.0);
                        if self.hold.is_some() {
                            badge(ui, BadgeKind::Hold);
                        } else {
                            badge(ui, BadgeKind::Agent);
                        }
                    } else {
                        let open = self.panel == Panel::History;
                        if icon_button(ui, open, "Flight history", draw_history).clicked() {
                            if open {
                                self.set_panel(now, Panel::None);
                            } else {
                                self.load_history();
                                self.set_panel(now, Panel::History);
                            }
                        }
                        self.mic_button(ui);
                        if !self.task.trim().is_empty() && !self.voice.listening() {
                            if send_circle(
                                ui,
                                if self.settings.live {
                                    "Fly (Enter)"
                                } else {
                                    "Preview (Enter)"
                                },
                            )
                            .clicked()
                            {
                                let ctx = ui.ctx().clone();
                                self.start(&ctx);
                            }
                        } else {
                            self.mode_toggle(ui);
                        }
                    }
                    ui.add_space(6.0);
                    if self.voice.listening() || self.voice.transcribing() {
                        self.voice_strip(ui);
                    } else {
                        self.task_field(ui, flying);
                    }
                });
            });
        });
    }

    /// Ultra-clean SkyDive-style capsule while the microphone is open.
    fn listening_pill(&mut self, ui: &mut egui::Ui) {
        let frame = egui::Frame::new().inner_margin(Margin::symmetric(8, 0));
        frame.show(ui, |ui| {
            ui.set_height(super::PILL_HEIGHT);
            ui.set_width(ui.available_width());
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                self.mark(ui, 19.0, true);
                if self.voice.transcribing() {
                    spinner(ui, ICE);
                    ui.label(
                        egui::RichText::new("Transcribing")
                            .font(sans_bold(13.0))
                            .color(INK),
                    );
                    return;
                }
                ui.label(
                    egui::RichText::new("Listening")
                        .font(sans_bold(13.0))
                        .color(INK),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if stop_circle(ui, "Done speaking (Enter) · Esc cancels").clicked() {
                        let ctx = ui.ctx().clone();
                        self.toggle_voice(&ctx);
                    }
                    self.mini_waveform(ui, 50.0);
                });
            });
        });
    }

    /// Minimal floating capsule while Wingmode flies; click to expand the flight log.
    fn flying_pill(&mut self, ui: &mut egui::Ui, now: f64) {
        let frame = egui::Frame::new().inner_margin(Margin::symmetric(8, 0));
        frame.show(ui, |ui| {
            ui.set_height(super::PILL_HEIGHT);
            ui.set_width(ui.available_width());
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                self.mark(ui, 19.0, false);
                let label = self
                    .log
                    .waypoints
                    .last()
                    .map(|w| w.text.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Flying");
                let text = ui.add(
                    egui::Label::new(egui::RichText::new(label).font(sans_bold(13.0)).color(INK))
                        .truncate()
                        .sense(Sense::click()),
                );
                if text.clicked() {
                    self.set_panel(now, Panel::Log);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    if stop_circle(ui, "Stop (Esc twice, anywhere)").clicked() {
                        self.stop_flight();
                    }
                    if icon_button(ui, false, "Show flight log", draw_log_dot).clicked() {
                        self.set_panel(now, Panel::Log);
                    }
                });
            });
        });
    }

    /// The mark doubles as the drag handle; it glows with volt (flying) or ice (listening).
    fn mark(&self, ui: &mut egui::Ui, size: f32, ice_glow: bool) {
        let (r, resp) =
            ui.allocate_exact_size(vec2(size + 2.0, size + 2.0), Sense::click_and_drag());
        let active = ice_glow || (self.flying() && self.hold.is_none());
        let t = ui
            .ctx()
            .animate_bool_with_time(Id::unique("mark-glow"), active, 0.25);
        if t > 0.0 {
            let glow = if ice_glow { ICE } else { VOLT };
            let time = ui.input(|i| i.time) as f32;
            let breath = if reduced() {
                0.5
            } else {
                0.5 - 0.5 * (time * std::f32::consts::TAU / 1.6).cos()
            };
            for i in 1..=4 {
                ui.painter().circle_filled(
                    r.center(),
                    size * 0.36 + i as f32 * (1.8 + breath * 1.1),
                    alpha(glow, t * 0.05),
                );
            }
        }
        let img_rect = Rect::from_center_size(r.center(), vec2(size, size));
        ui.painter().image(
            self.mark.id(),
            img_rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
        if resp.drag_started() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        resp.on_hover_text("Drag to move");
    }

    fn task_field(&mut self, ui: &mut egui::Ui, flying: bool) {
        let id = Id::unique(TASK_ID);
        let focused = ui.memory(|m| m.has_focus(id));

        // ↑ ↓ walk through recent tasks, like a shell.
        if focused && !flying {
            let shown = self.shown_recents();
            let up = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowUp));
            let down = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowDown));
            if !shown.is_empty() && (up || down) {
                let next = match (self.recall, down) {
                    (None, true) => Some(0),
                    (None, false) => Some(shown.len() - 1),
                    (Some(i), true) if i + 1 < shown.len() => Some(i + 1),
                    (Some(_), true) => None,
                    (Some(0), false) => None,
                    (Some(i), false) => Some(i - 1),
                };
                self.recall = next;
                self.task = match next {
                    Some(i) => shown[i].clone(),
                    None => self.typed.clone(),
                };
                move_cursor_to_end(ui, id, &self.task);
            }
        }

        let now = ui.input(|i| i.time);
        let hint = match &self.voice.hint {
            Some((h, until)) if *until > now => h.clone(),
            _ => "Ask Wingmode".to_owned(),
        };
        let edit = egui::TextEdit::singleline(&mut self.task)
            .id(id)
            .hint_text(egui::RichText::new(hint).font(sans(14.0)).color(INK_MUTED))
            .font(sans(14.0))
            .text_color(if flying { INK_MUTED } else { INK })
            .frame(egui::Frame::NONE)
            .align(egui::Align2::LEFT_CENTER)
            .desired_width(ui.available_width())
            .interactive(!flying);
        let resp = ui.add(edit);
        if resp.changed() {
            self.typed = self.task.clone();
            self.recall = None;
        }
        if self.focus_task && !flying {
            resp.request_focus();
            move_cursor_to_end(ui, id, &self.task);
            self.focus_task = false;
        }
        if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            let ctx = ui.ctx().clone();
            self.start(&ctx);
        }
    }

    /// Preview (plan only) or Fly (act). The chosen side is ink; volt stays for the agent.
    fn mode_toggle(&mut self, ui: &mut egui::Ui) {
        let mut i = usize::from(self.settings.live);
        let tips = [
            "Preview: plan only, touch nothing",
            "Fly: Wingmode acts. Press Esc twice to stop.",
        ];
        if segmented(ui, Id::unique("mode"), &["PREVIEW", "FLY"], &mut i, &tips) {
            self.settings.live = i == 1;
            self.settings.save();
        }
    }

    /// Recent tasks that match what is typed, newest first (at most four).
    pub(super) fn shown_recents(&self) -> Vec<String> {
        if !(self.has_key() || self.quiet) || self.panel != Panel::None {
            return Vec::new();
        }
        let q = self.typed.trim().to_lowercase();
        self.recents
            .iter()
            .filter(|r| q.is_empty() || (r.to_lowercase().contains(&q) && r.to_lowercase() != q))
            .take(4)
            .cloned()
            .collect()
    }

    pub(super) fn recents(&mut self, ui: &mut egui::Ui) {
        let shown = self.shown_recents();
        let mut picked = None;
        egui::Frame::new()
            .inner_margin(Margin {
                left: 8,
                right: 8,
                top: 6,
                bottom: 8,
            })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.add_space(10.0);
                    section_caption(ui, "Recent", INK_MUTED);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(10.0);
                        readout(ui, "↑ ↓ · Enter");
                    });
                });
                ui.add_space(2.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.spacing_mut().interact_size.y = 20.0;
                let now = ui.input(|i| i.time) as f32;
                for (i, task) in shown.iter().enumerate() {
                    let age = now - self.panel_since as f32 - i as f32 * 0.03;
                    ui.scope(|ui| {
                        ui.multiply_opacity(arrival(ui, age, arrive()));
                        let selected = self.recall == Some(i);
                        let r = list_row(ui, Id::unique(("recent", i)), selected, |ui| {
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(task)
                                            .font(sans(13.5))
                                            .color(if selected { INK } else { INK_MUTED }),
                                    )
                                    .truncate(),
                                );
                            });
                        });
                        if r.clicked() {
                            picked = Some(task.clone());
                        }
                    });
                }
            });
        if let Some(t) = picked {
            self.task = t.clone();
            self.typed = t;
            self.recall = None;
            self.focus_task = true;
            move_cursor_to_end(ui, Id::unique(TASK_ID), &self.task);
        }
    }
}

fn move_cursor_to_end(ui: &egui::Ui, id: Id, text: &str) {
    if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), id) {
        let end = egui::text::CCursor::new(text.chars().count());
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::one(end)));
        state.store(ui.ctx(), id);
    }
}
