//! The window: past flights and the settings, or the first-run welcome, in one frame with a
//! bar to drag it by and a list on the left. Everything else happens on the Island.

use egui::{Align, CornerRadius, Id, Layout, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, vec2};

use super::WingmodeApp;
use super::settings::Tab;
use crate::style::*;
use crate::tray;
use crate::widgets::*;
use crate::win;

/// Logical pixels. On a low screen the window is less tall.
pub const SIZE: [f32; 2] = [720.0, 640.0];
/// Room for the Island above it, and as much below.
const CLEAR: f32 = 96.0;
const BAR: f32 = 48.0;
const SIDE: f32 = 178.0;
/// Above and below what is on a page.
pub const EDGE: f32 = 20.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Window {
    Pages,
    Welcome,
}

impl WingmodeApp {
    pub(super) fn open_window(&mut self, window: Window, now: f64) {
        if self.window == Some(window) {
            win::bring_to_front(self.hwnd);
            return;
        }
        let was_open = self.window.replace(window).is_some();
        self.window_since = now;
        self.flights.confirm_clear = false;
        if !was_open {
            self.present_window();
        }
    }

    /// Opens the window on one page.
    pub(super) fn open_page(&mut self, tab: Tab, now: f64) {
        self.sync_settings();
        self.open_tab(tab);
        self.open_window(Window::Pages, now);
    }

    /// Opens the settings where the person left them.
    pub(super) fn open_settings(&mut self, now: f64) {
        let tab = match self.page.tab {
            Tab::Flights => Tab::Model,
            t => t,
        };
        self.open_page(tab, now);
    }

    /// Puts the window on screen, in the middle.
    pub(super) fn present_window(&self) {
        let area = self.screen.area;
        win::place(self.hwnd, area, self.window_size(self.screen.scale));
        if self.quiet {
            win::keep_on_top(self.hwnd);
            win::show_quietly(self.hwnd);
        } else {
            win::bring_to_front(self.hwnd);
        }
    }

    /// The window's size in pixels, `scale` of them to a logical one.
    fn window_size(&self, scale: f32) -> (i32, i32) {
        let zoom = self.ctx.zoom_factor();
        let room = self.screen.area.h as f32 / (self.screen.scale * zoom) - 2.0 * CLEAR;
        let height = SIZE[1].min(room).max(400.0);
        let px = |v: f32| (v * scale * zoom).round() as i32;
        (px(SIZE[0]), px(height))
    }

    pub(super) fn close_window(&mut self) {
        if self.window == Some(Window::Welcome) {
            self.settings.onboarded = true;
            self.save_settings();
            self.point_at_island();
        }
        self.window = None;
        if self.quiet {
            // Nothing in the tray could bring it back.
            self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        win::hide(self.hwnd);
        self.shortcut.give_back_focus();
    }

    pub(super) fn window_ui(&mut self, ui: &mut Ui) {
        let Some(window) = self.window else { return };
        let now = ui.input(|i| i.time);
        let native = ui.pixels_per_point() / self.ctx.zoom_factor();
        win::resize(self.hwnd, self.window_size(native));

        let all = ui.max_rect();
        let (bar, rest) = all.split_top_bottom_at_y(all.top() + BAR);
        let (side, page) = rest.split_left_right_at_x(rest.left() + SIDE);
        let p = ui.painter();
        p.rect_filled(bar, CornerRadius::ZERO, SURFACE_100);
        p.rect_filled(side, CornerRadius::ZERO, SURFACE_100);
        p.hline(all.x_range(), bar.bottom(), Stroke::new(1.0, LINE));
        p.vline(side.right(), side.y_range(), Stroke::new(1.0, LINE));

        let mut close = self.title_bar(ui, bar);
        let mut side = child(
            ui,
            side.shrink2(vec2(12.0, 16.0)),
            Layout::top_down(Align::LEFT),
        );
        side.spacing_mut().item_spacing.y = 4.0;
        // What just opened fades in.
        let age = (now - self.window_since) as f32;
        ui.multiply_opacity(arrival(ui, age, arrive()));
        let page = page.shrink2(vec2(24.0, 0.0));
        match window {
            Window::Pages => {
                self.tabs(&mut side, now);
                self.page(ui, page);
            }
            Window::Welcome => {
                close |= self.welcome_steps(&mut side);
                self.welcome(ui, page.shrink2(vec2(0.0, EDGE)));
            }
        }

        // Esc leaves a field first, then the window.
        let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
        let focused = ui.memory(|m| m.focused().is_some());
        let had_field = std::mem::replace(&mut self.had_field, focused);
        if close || (esc && !had_field) {
            self.close_window();
        }
    }

    /// The bar on top: the mark, the name, and the way out. Returns whether that was pressed.
    fn title_bar(&self, ui: &mut Ui, rect: Rect) -> bool {
        let drag = ui.interact(rect, Id::unique("window-bar"), Sense::drag());
        if drag.drag_started_by(egui::PointerButton::Primary) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        let row = Layout::left_to_right(Align::Center);
        let mut ui = child(ui, rect.shrink2(vec2(20.0, 0.0)), row);
        brand_mark(&mut ui, 22.0);
        ui.add_space(5.0);
        ui.label(
            egui::RichText::new("Wingmode")
                .font(sans_bold(14.5))
                .color(INK),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            icon_button(ui, "Close (Esc)", draw_close).clicked()
        })
        .inner
    }

    /// The list of pages: the flights, then the settings.
    fn tabs(&mut self, ui: &mut Ui, now: f64) {
        let mut pick = None;
        let mut item = |ui: &mut Ui, tab: Tab| {
            if side_item(ui, tab.label(), self.page.tab == tab).clicked() {
                pick = Some(tab);
            }
        };
        item(ui, Tab::Flights);
        ui.add_space(6.0);
        rule(ui);
        ui.add_space(6.0);
        for tab in Tab::SETTINGS {
            item(ui, tab);
        }
        ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            if small_button(ui, "Quit Wingmode", ButtonStyle::Ghost).clicked() {
                tray::QUITTING.store(true, std::sync::atomic::Ordering::SeqCst);
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
            if small_button(ui, "Show welcome", ButtonStyle::Ghost).clicked() {
                self.welcome.go(0, now);
                self.window = Some(Window::Welcome);
                self.window_since = now;
            }
        });
        if let Some(tab) = pick {
            self.open_tab(tab);
        }
    }
}

pub fn child(ui: &mut Ui, rect: Rect, layout: Layout) -> Ui {
    ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(layout))
}

/// A line of the list on the left.
fn side_item(ui: &mut Ui, label: &str, active: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    name_it(&resp, egui::Role::Tab, label);
    let hovered = resp.hovered();
    let p = ui.painter();
    let radius = CornerRadius::same(10);
    if active {
        let edge = Stroke::new(1.0, alpha(INK, 0.14));
        p.rect(rect, radius, alpha(INK, 0.10), edge, StrokeKind::Inside);
        let bar = Rect::from_min_size(
            Pos2::new(rect.left() + 3.0, rect.top() + 9.0),
            vec2(3.0, rect.height() - 18.0),
        );
        p.rect_filled(bar, CornerRadius::same(2), VOLT);
    } else if hovered {
        p.rect_filled(rect, radius, alpha(INK, 0.05));
    }
    let font = if active { sans_bold(13.0) } else { sans(13.0) };
    let ink = if active || hovered { INK } else { INK_MUTED };
    p.text(
        Pos2::new(rect.left() + 14.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        font,
        ink,
    );
    focus_ring(ui, &resp, rect, 10);
    resp
}
