//! The pages of the window: the settings are in the modules below, the flights in
//! [`super::flights`].

mod general;
mod model;
mod privacy;
mod safety;
mod tools;

use egui::{Align, CornerRadius, Id, Layout, Margin, Rect, Stroke, Ui, vec2};

use super::WingmodeApp;
use super::window::child;
use crate::style::*;
use crate::widgets::*;

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Tab {
    Flights,
    #[default]
    Model,
    Flight,
    Safety,
    Tools,
    Voice,
    App,
    Privacy,
    Checkup,
}

impl Tab {
    pub const SETTINGS: [Self; 8] = [
        Self::Model,
        Self::Flight,
        Self::Safety,
        Self::Tools,
        Self::Voice,
        Self::App,
        Self::Privacy,
        Self::Checkup,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Flights => "History",
            Self::Model => "Model",
            Self::Flight => "Flight",
            Self::Safety => "Safety",
            Self::Tools => "Tools",
            Self::Voice => "Voice",
            Self::App => "App",
            Self::Privacy => "Privacy",
            Self::Checkup => "Check-up",
        }
    }
}

/// What the pages remember.
#[derive(Default)]
pub struct Page {
    pub tab: Tab,
    model: model::ModelPage,
    safety: safety::SafetyPage,
    pub tools: tools::ToolsPage,
    pub general: general::GeneralPage,
    privacy: privacy::PrivacyPage,
    checkup: privacy::CheckupPage,
    /// Settings could not be written.
    pub error: Option<String>,
}

pub(super) fn title(ui: &mut Ui, text: &str) -> egui::Response {
    ui.label(
        egui::RichText::new(text.to_uppercase())
            .font(display_font(18.0))
            .color(INK),
    )
}

pub(super) fn section_card(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(SURFACE_300)
        .stroke(Stroke::new(1.0, LINE))
        .corner_radius(CornerRadius::same(16))
        .inner_margin(Margin::symmetric(18, 15))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(8.0, 4.0);
            add(ui);
        });
}

/// A title with a hint on the left, its control on the right.
fn setting_row(ui: &mut Ui, title: &str, hint: &str, control: impl FnOnce(&mut Ui)) {
    let total_w = ui.available_width();
    let text_w = (total_w - 116.0).max(160.0);
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(vec2(text_w, 0.0), Layout::top_down(Align::LEFT), |ui| {
            ui.set_max_width(text_w);
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.label(egui::RichText::new(title).font(sans_bold(13.5)).color(INK));
            ui.add(
                egui::Label::new(egui::RichText::new(hint).font(sans(12.0)).color(INK_MUTED))
                    .wrap(),
            );
        });
        ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
            control(ui);
        });
    });
}

/// A row with a switch. True when the person flips it.
pub(super) fn switch_row(ui: &mut Ui, title: &str, hint: &str, on: &mut bool) -> bool {
    let mut flipped = false;
    setting_row(ui, title, hint, |ui| {
        flipped = switch(ui, title, on).changed()
    });
    flipped
}

/// One of a few set values, as a switch with segments. A value from the settings file that is
/// not among them gets a segment of its own, in its place by size (0, for "no limit", is last).
fn presets<T: PartialOrd + Copy>(
    ui: &mut Ui,
    id: &str,
    values: &[T],
    now: T,
    label: impl Fn(T) -> String,
) -> Option<T> {
    let mut all = values.to_vec();
    if !all.contains(&now) {
        let at = (0..all.len()).find(|&i| all[i] > now || (i > 0 && all[i] < all[i - 1]));
        all.insert(at.unwrap_or(all.len()), now);
    }
    let labels: Vec<String> = all.iter().map(|v| label(*v)).collect();
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    let mut i = all.iter().position(|v| *v == now).unwrap_or(0);
    segmented(ui, Id::unique(id), &labels, &mut i).then(|| all[i])
}

impl WingmodeApp {
    pub(super) fn open_tab(&mut self, tab: Tab) {
        self.page.tab = tab;
        match tab {
            Tab::Flights if !self.demo => self.load_flights(),
            Tab::Safety if self.demo => self.page.safety.pretend(),
            Tab::Safety => self.page.safety.look_around(),
            Tab::Tools if self.demo => self.page.tools.pretend(),
            Tab::Model if self.demo => self.page.model.pretend(&self.settings.local_url),
            Tab::Privacy => self.page.privacy = privacy::PrivacyPage::default(),
            _ => {}
        }
    }

    /// The chosen page, in `rect` of the window.
    pub(super) fn page(&mut self, ui: &mut Ui, rect: Rect) {
        let mut ui = child(ui, rect, Layout::top_down(Align::LEFT));
        // Each page keeps its own place.
        let scroll = egui::ScrollArea::vertical()
            .id_salt(self.page.tab.label())
            .auto_shrink([false, false]);
        scroll.show(&mut ui, |ui| {
            ui.set_width(rect.width());
            ui.add_space(super::window::EDGE);
            ui.spacing_mut().item_spacing.y = 14.0;
            if let Some(e) = &self.page.error {
                note(ui, &format!("Not saved: {e}"), true);
            }
            match self.page.tab {
                Tab::Flights => self.flights_page(ui),
                Tab::Model => self.model_page(ui),
                Tab::Flight => self.flight_page(ui),
                Tab::Safety => self.safety_page(ui),
                Tab::Tools => self.tools_page(ui),
                Tab::Voice => self.voice_page(ui),
                Tab::App => self.app_page(ui),
                Tab::Privacy => self.privacy_page(ui),
                Tab::Checkup => self.checkup_page(ui),
            }
            ui.add_space(super::window::EDGE - 14.0);
        });
    }
}
