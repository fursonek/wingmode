//! The first-run welcome, in four steps: the model, who is in charge, the voice, a first
//! preview. Each shows the Island as it looks then.

use egui::{Align, Color32, CornerRadius, Layout, Pos2, Rect, Sense, Stroke, Ui, vec2};
use wingmode_core::RiskClass;
use wingmode_overlay::{FlySteps, IslandView, ListenLabel, ResultTone, Tone};

use super::WingmodeApp;
use super::settings::title;
use super::window::child;
use crate::style::*;
use crate::widgets::*;

const STEPS: [&str; 4] = ["Pick a model", "Stay in charge", "Say it", "Try it"];
const SAMPLE: &str = "Open Notepad and write a shopping list for pancakes";
/// The pictures' ground: an evening sky, for the black Island to stand out on.
const SKY: Color32 = Color32::from_rgb(0xa8, 0xd8, 0xff);

#[derive(Default)]
pub struct Welcome {
    step: usize,
    since: f64,
}

impl Welcome {
    pub fn go(&mut self, step: usize, now: f64) {
        self.step = step.min(STEPS.len() - 1);
        self.since = now;
    }
}

impl WingmodeApp {
    /// The steps, on the left. Returns whether the person has seen enough.
    pub(super) fn welcome_steps(&mut self, ui: &mut Ui) -> bool {
        let now = ui.input(|i| i.time);
        for (i, name) in STEPS.iter().enumerate() {
            if step_item(ui, i, name, self.welcome.step).clicked() {
                self.welcome.go(i, now);
            }
        }
        ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
            small_button(ui, "Skip the welcome", ButtonStyle::Ghost).clicked()
        })
        .inner
    }

    pub(super) fn welcome(&mut self, ui: &mut Ui, rect: Rect) {
        let now = ui.input(|i| i.time);
        let step = self.welcome.step;
        let (top, foot) = rect.split_top_bottom_at_y(rect.bottom() - 34.0);

        // Each step slides in from the right.
        let t = arrival(ui, (now - self.welcome.since) as f32, motion(0.28));
        let shifted = top.translate(vec2((1.0 - t) * 18.0, 0.0));
        let mut page = child(ui, shifted, Layout::top_down(Align::LEFT));
        page.multiply_opacity(t);
        page.spacing_mut().item_spacing.y = 8.0;
        picture(&mut page, step);
        page.add_space(12.0);
        match step {
            0 => self.welcome_model(&mut page),
            1 => welcome_charge(&mut page),
            2 => self.welcome_voice(&mut page),
            _ => welcome_preview(&mut page),
        }

        let mut foot = child(ui, foot, Layout::right_to_left(Align::Center));
        let last = step + 1 == STEPS.len();
        let next = if last { "Try a preview" } else { "Next" };
        if button(&mut foot, next, ButtonStyle::Primary).clicked() {
            if last {
                self.settings.live = false;
                self.close_window();
                self.notice = None;
                self.task = SAMPLE.into();
                self.typed = SAMPLE.into();
                self.start(&foot.ctx().clone());
            } else {
                self.welcome.go(step + 1, now);
            }
        }
        if last && button(&mut foot, "Done", ButtonStyle::Ghost).clicked() {
            self.close_window();
        }
        if step > 0 && button(&mut foot, "Back", ButtonStyle::Ghost).clicked() {
            self.welcome.go(step - 1, now);
        }
        if step == 0 && !self.has_key() {
            note(&mut foot, "You can add the key later, in Settings.", false);
        }
    }

    /// After the welcome everything is on the Island: it says how to start.
    pub(super) fn point_at_island(&mut self) {
        let how = if self.hears() { "say" } else { "type" };
        let words = format!("Press {} and {how} what to do", self.shortcut.label());
        self.notify(Tone::Volt, words, self.ctx.input(|i| i.time) + 8.0);
    }

    fn welcome_model(&mut self, ui: &mut Ui) {
        title(ui, "Let it fly.");
        body(
            ui,
            "Say what to do, and Wingmode does it on this PC: it reads the screen, asks a model \
             for the next step and moves the mouse and keyboard. Which model should fly?",
        );
        ui.add_space(6.0);
        self.provider_switch(ui);
        ui.add_space(4.0);
        self.key_section(ui);
        if self.settings.provider == "local" {
            note(
                ui,
                "Nothing leaves this PC. Pick the model in Settings, Model.",
                false,
            );
        }
    }

    fn welcome_voice(&mut self, ui: &mut Ui) {
        title(ui, "Just say it.");
        body(
            ui,
            "Press the keys in any app and say what to do. Tap them to talk hands-free, or hold \
             them while you speak. A tap on the Island does the same.",
        );
        ui.add_space(4.0);
        keycaps(ui, &self.shortcut.label());
        ui.add_space(8.0);
        caption(ui, "Speech to text, on this PC");
        self.hearing_row(ui);
        if !self.hears() {
            note(
                ui,
                "It downloads while you go on. Typing always works.",
                false,
            );
        }
    }
}

fn welcome_charge(ui: &mut Ui) {
    title(ui, "You stay in charge.");
    body(
        ui,
        "Before anything permanent Wingmode stops and asks. Only your own click or key press \
         counts as a yes.",
    );
    ui.add_space(8.0);
    for (key, name, words) in [
        (
            "Esc+Esc",
            "Press Esc twice to take over",
            "Anywhere, at any moment. Wingmode lets go at once.",
        ),
        (
            "Mouse",
            "Touch the mouse or keyboard to pause",
            "Wingmode lets go, and goes on only when you say so.",
        ),
    ] {
        ui.horizontal_top(|ui| {
            let left = ui.cursor().left();
            keycaps(ui, key);
            // The words of both start at the same place.
            ui.add_space(left + 84.0 - ui.cursor().left());
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(egui::RichText::new(name).font(sans_bold(14.0)).color(INK));
                ui.label(egui::RichText::new(words).font(sans(13.0)).color(INK_MUTED));
            });
        });
        ui.add_space(4.0);
    }
}

fn welcome_preview(ui: &mut Ui) {
    title(ui, "Start with a preview.");
    body(
        ui,
        "A preview plans the first step and shows it, and touches nothing. When the plan looks \
         right, press Run it. This one asks:",
    );
    ui.add_space(4.0);
    ui.label(egui::RichText::new(SAMPLE).font(sans_bold(15.0)).color(INK));
}

/// A step in the list: its number, or a check once it is behind.
fn step_item(ui: &mut Ui, i: usize, name: &str, now: usize) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    name_it(&resp, egui::Role::Button, name);
    let here = i == now;
    let lit = here || resp.hovered();
    let p = ui.painter();
    let c = Pos2::new(rect.left() + 16.0, rect.center().y);
    if i < now {
        p.circle_filled(c, 10.0, alpha(OK, 0.14));
        check(p, c, OK);
    } else {
        let (fill, ink) = if here {
            (INK, ON_INK)
        } else {
            (alpha(INK, 0.08), INK_MUTED)
        };
        p.circle_filled(c, 10.0, fill);
        let number = (i + 1).to_string();
        p.text(c, egui::Align2::CENTER_CENTER, number, sans_bold(11.5), ink);
    }
    p.text(
        Pos2::new(rect.left() + 36.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        name,
        if here { sans_bold(13.0) } else { sans(13.0) },
        if lit { INK } else { INK_MUTED },
    );
    focus_ring(ui, &resp, rect, 10);
    resp
}

/// The Island at that moment, on a piece of screen.
fn picture(ui: &mut Ui, step: usize) {
    let view = match step {
        0 => IslandView::Fly {
            step: "Find Marta's message".into(),
            count: "3 · 6s".into(),
            actions: 4,
            progress: 0.4,
            caption: None,
            steps: FlySteps::default(),
            passthrough: false,
            speaking: false,
        },
        1 => IslandView::Hold {
            kicker: "Needs your OK".into(),
            meta: "Clicks “Send” · Outlook".into(),
            question: "Send this reply to Marta?".into(),
            lit: None,
            verb: RiskClass::Send.verb().into(),
            danger: false,
            settled: true,
            reply: String::new(),
            listening: false,
            level: 0.0,
            hint: "Enter to approve · Esc to skip".into(),
            countdown: 0.8,
            speaking: false,
        },
        2 => IslandView::Listen {
            said: "Reply to Marta that Friday works".into(),
            tentative: 0,
            label: ListenLabel::Listening,
            level: 0.6,
        },
        _ => IslandView::Result {
            tone: ResultTone::Preview,
            lead: "Preview".into(),
            meta: "1 step · 1.2s".into(),
            message: "Nothing was touched yet.".into(),
            lit: None,
            primary: Some("Run it".into()),
            show_trace: false,
            trace: Vec::new(),
            copied: false,
            follow: None,
            speaking: false,
        },
    };
    let (_, tall, _) = wingmode_overlay::island::island_target(&view, false);
    let size = vec2(ui.available_width(), tall.max(96.0) + 44.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    p.rect_filled(rect, CornerRadius::same(16), SKY);
    if step == 0 {
        screen_frame(&p, rect.shrink(12.0));
    }
    island_picture(ui, &p, &view, rect.center() - vec2(0.0, tall / 2.0));
}

/// The brackets in the corners of the screen while Wingmode flies.
fn screen_frame(p: &egui::Painter, r: Rect) {
    for (c, dx, dy) in [
        (r.left_top(), 1.0, 1.0),
        (r.right_top(), -1.0, 1.0),
        (r.left_bottom(), 1.0, -1.0),
        (r.right_bottom(), -1.0, -1.0),
    ] {
        let arm = 14.0;
        let points = vec![c + vec2(dx * arm, 0.0), c, c + vec2(0.0, dy * arm)];
        p.add(egui::Shape::line(
            points.clone(),
            Stroke::new(4.6, SURFACE_100),
        ));
        p.add(egui::Shape::line(points, Stroke::new(2.2, VOLT)));
    }
}
