//! Signs and icons, drawn.

use egui::{Color32, CornerRadius, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui, vec2};

use super::alpha;
use crate::style::*;

/// A small × for closing. `t` is how far the pointer is over it, 0 to 1.
pub fn draw_close(p: &egui::Painter, rect: Rect, ink: Color32, t: f32) {
    let c = rect.center();
    let s = 4.5 + t * 0.5;
    let stroke = Stroke::new(1.6, ink);
    p.line_segment([c + vec2(-s, -s), c + vec2(s, s)], stroke);
    p.line_segment([c + vec2(-s, s), c + vec2(s, -s)], stroke);
}

/// A check mark in a circle of 20.
pub fn check(p: &egui::Painter, c: Pos2, ink: Color32) {
    let turn = [vec2(-3.6, 0.2), vec2(-1.1, 2.8), vec2(3.8, -2.6)];
    p.add(Shape::line(
        turn.map(|d| c + d).to_vec(),
        Stroke::new(1.7, ink),
    ));
}

/// The mark: two darts, the lead in ink, its wingman in volt.
pub fn brand_mark(ui: &mut Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    let p = ui.painter();
    p.rect(
        rect,
        CornerRadius::same((size * 0.32) as u8),
        alpha(INK, 0.08),
        Stroke::new(1.0, alpha(INK, 0.14)),
        StrokeKind::Inside,
    );
    let inside = rect.shrink(size * 0.18);
    let at = |(x, y): (f32, f32)| inside.min + vec2(x, y) * (inside.width() / 100.0);
    let lead = [(7.0, 7.0), (65.0, 30.2), (42.96, 42.96), (30.2, 65.0)].map(at);
    let wing = [(35.0, 35.0), (93.0, 58.2), (70.96, 70.96), (58.2, 93.0)].map(at);
    p.add(Shape::convex_polygon(lead.to_vec(), INK, Stroke::NONE));
    // A gap where the two meet.
    let gap = Stroke::new(1.5, SURFACE_100);
    p.add(Shape::convex_polygon(wing.to_vec(), VOLT, gap));
    p.add(Shape::convex_polygon(wing.to_vec(), VOLT, Stroke::NONE));
}
