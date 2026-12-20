//! The app's own widgets, painted to the brand: buttons, switches, badges, pins and readouts.
//! Every state change eases instead of snapping; nothing moves for longer than a fifth of a
//! second except the live signals (the control badge and the pin of the waypoint in flight).

use std::f32::consts::TAU;
use std::sync::atomic::{AtomicBool, Ordering};

use eframe::egui::{
    self, Color32, CornerRadius, FontId, Id, Margin, Pos2, Rect, Response, Sense, Shape, Stroke,
    StrokeKind, Ui, text::LayoutJob, vec2,
};
use wingmode_core::RiskClass;

use crate::style::*;

static REDUCED: AtomicBool = AtomicBool::new(false);

/// Reduced motion: no easing, no breathing badge, no pings. Follows Windows' "Animation
/// effects" switch, or the app's own setting.
pub fn set_reduced(on: bool) {
    REDUCED.store(on, Ordering::Relaxed);
}

pub fn reduced() -> bool {
    REDUCED.load(Ordering::Relaxed)
}

/// `secs`, or nothing with reduced motion.
pub fn motion(secs: f32) -> f32 {
    if reduced() { 0.0 } else { secs }
}

/// Ease for state changes (hover, select, open).
pub fn quick() -> f32 {
    motion(0.14)
}

/// Ease for things that arrive (panels, rows).
pub fn arrive() -> f32 {
    motion(0.22)
}

/// Cubic ease-out on `0..=1`.
pub fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// How far in an arrival that began `age` seconds ago is, eased. Keeps the frames coming
/// until it is done.
pub fn arrival(ui: &Ui, age: f32, length: f32) -> f32 {
    if length <= 0.0 {
        return 1.0;
    }
    if age < length {
        ui.ctx().request_repaint();
    }
    ease_out(age / length)
}

pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_unmultiplied(
        m(a.r(), b.r()),
        m(a.g(), b.g()),
        m(a.b(), b.b()),
        m(a.a(), b.a()),
    )
}

/// `color` at `alpha` (0..=1) of its own opacity.
pub fn alpha(color: Color32, alpha: f32) -> Color32 {
    color.gamma_multiply(alpha.clamp(0.0, 1.0))
}

pub fn tracked(text: &str, font: FontId, color: Color32, spacing: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.append(
        text,
        0.0,
        egui::TextFormat {
            font_id: font,
            color,
            extra_letter_spacing: spacing,
            ..Default::default()
        },
    );
    job
}

/// Hover as a smooth 0..=1.
fn hover_t(ui: &Ui, resp: &Response) -> f32 {
    ui.ctx()
        .animate_bool_with_time(resp.id.with("hover"), resp.hovered(), quick())
}

fn press_t(ui: &Ui, resp: &Response) -> f32 {
    ui.ctx().animate_bool_with_time(
        resp.id.with("press"),
        resp.is_pointer_button_down_on(),
        0.08,
    )
}

/// The keyboard focus ring: ice, a little outside the shape.
pub fn focus_ring(ui: &Ui, resp: &Response, rect: Rect, radius: u8) {
    if resp.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(3.0),
            CornerRadius::same(radius.saturating_add(3)),
            Stroke::new(2.0, ICE),
            StrokeKind::Outside,
        );
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ButtonStyle {
    /// The one main action of a view: ink fill.
    Primary,
    /// Permanent actions only.
    Danger,
    Secondary,
    Ghost,
}

/// A pill button, 38 px tall.
pub fn button(ui: &mut Ui, text: &str, style: ButtonStyle) -> Response {
    button_sized(ui, text, style, 34.0)
}

pub fn small_button(ui: &mut Ui, text: &str, style: ButtonStyle) -> Response {
    button_sized(ui, text, style, 28.0)
}

fn button_sized(ui: &mut Ui, text: &str, style: ButtonStyle, height: f32) -> Response {
    let font = sans_bold(if height < 32.0 { 12.5 } else { 13.5 });
    let galley = ui.fonts_mut(|f| f.layout_no_wrap(text.into(), font, INK));
    let pad = if height < 32.0 { 11.0 } else { 14.0 };
    let size = vec2(galley.size().x + 2.0 * pad, height);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let h = hover_t(ui, &resp);
    let p = press_t(ui, &resp);
    let rect_drawn = rect.shrink(p * 1.2);
    let (fill, ink, stroke) = match style {
        ButtonStyle::Primary => (
            lerp_color(INK, Color32::WHITE, h * 0.9),
            ON_INK,
            Stroke::NONE,
        ),
        ButtonStyle::Danger => (
            lerp_color(DANGER, Color32::from_rgb(255, 140, 112), h),
            ON_DANGER,
            Stroke::NONE,
        ),
        ButtonStyle::Secondary => (
            alpha(SURFACE_300, h),
            INK,
            Stroke::new(1.0, lerp_color(LINE_STRONG, INK_MUTED, h)),
        ),
        ButtonStyle::Ghost => (
            alpha(SURFACE_300, h),
            lerp_color(INK_MUTED, INK, h),
            Stroke::NONE,
        ),
    };
    let radius = CornerRadius::same(if height < 32.0 { 7 } else { 9 });
    let painter = ui.painter();
    painter.rect(rect_drawn, radius, fill, stroke, StrokeKind::Inside);
    painter.galley_with_override_text_color(rect_drawn.center() - galley.size() / 2.0, galley, ink);
    focus_ring(ui, &resp, rect, if height < 32.0 { 7 } else { 9 });
    resp
}

/// A painted square icon button (26 px). `draw` paints the glyph in the given ink.
pub fn icon_button(
    ui: &mut Ui,
    active: bool,
    tip: &str,
    draw: impl FnOnce(&egui::Painter, Rect, Color32, f32),
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
    let resp = resp
        .on_hover_text(tip)
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let h = hover_t(ui, &resp).max(ui.ctx().animate_bool_with_time(
        resp.id.with("active"),
        active,
        quick(),
    ));
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(13), alpha(SURFACE_300, h));
    draw(painter, rect, lerp_color(INK_MUTED, INK, h), h);
    focus_ring(ui, &resp, rect, 13);
    resp
}

/// Iconic circular stop control: bright disk with a dark rounded square inside.
pub fn stop_circle(ui: &mut Ui, tip: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
    let resp = resp
        .on_hover_text(tip)
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let h = hover_t(ui, &resp);
    let p_t = press_t(ui, &resp);
    let r = 10.5 - p_t * 0.8 + h * 0.5;
    let p = ui.painter();
    p.circle_filled(rect.center(), r, lerp_color(INK, Color32::WHITE, h));
    let sq = Rect::from_center_size(rect.center(), vec2(7.0, 7.0));
    p.rect_filled(sq, CornerRadius::same(2), SURFACE_100);
    focus_ring(ui, &resp, rect, 12);
    resp
}

/// Compact circular send arrow shown when the task field has text.
pub fn send_circle(ui: &mut Ui, tip: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
    let resp = resp
        .on_hover_text(tip)
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let h = hover_t(ui, &resp);
    let p_t = press_t(ui, &resp);
    let r = 10.5 - p_t * 0.8 + h * 0.5;
    let p = ui.painter();
    let c = rect.center();
    p.circle_filled(c, r, lerp_color(INK, Color32::WHITE, h));
    let st = Stroke::new(1.7, SURFACE_100);
    p.line_segment([c + vec2(0.0, 3.8), c + vec2(0.0, -3.5)], st);
    p.line_segment([c + vec2(-3.2, -0.5), c + vec2(0.0, -3.6)], st);
    p.line_segment([c + vec2(3.2, -0.5), c + vec2(0.0, -3.6)], st);
    focus_ring(ui, &resp, rect, 12);
    resp
}

/// Minimal chevron-down / expand glyph for opening the flight log from the compact pill.
pub fn draw_log_dot(p: &egui::Painter, rect: Rect, ink: Color32, t: f32) {
    let c = rect.center();
    let dy = t * 0.8;
    let st = Stroke::new(1.5, ink);
    p.line_segment([c + vec2(-4.0, -1.5 + dy), c + vec2(0.0, 2.2 + dy)], st);
    p.line_segment([c + vec2(4.0, -1.5 + dy), c + vec2(0.0, 2.2 + dy)], st);
}

/// Three slider rails; the knobs slide when it is hovered or open.
pub fn draw_settings(p: &egui::Painter, rect: Rect, ink: Color32, t: f32) {
    let c = rect.center();
    for (dy, (from, to)) in [
        (-5.0f32, (3.0f32, -2.0f32)),
        (0.0, (-3.5, 3.0)),
        (5.0, (1.5, -3.5)),
    ] {
        let y = c.y + dy;
        let knob = a_to_b(from, to, t);
        p.line_segment(
            [Pos2::new(c.x - 7.0, y), Pos2::new(c.x + 7.0, y)],
            Stroke::new(1.5, ink),
        );
        p.circle_filled(Pos2::new(c.x + knob, y), 2.6, SURFACE_200);
        p.circle_stroke(Pos2::new(c.x + knob, y), 2.2, Stroke::new(1.5, ink));
    }
}

fn a_to_b(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * ease_out(t)
}

/// A clock face with a back-arrow: the flight history. The hand turns back on hover.
pub fn draw_history(p: &egui::Painter, rect: Rect, ink: Color32, t: f32) {
    let c = rect.center();
    let r = 7.0;
    let stroke = Stroke::new(1.5, ink);
    // An open circle (from 40° to 360°), its gap marked by an arrowhead.
    let start = 0.75 * TAU / 6.0;
    let pts: Vec<Pos2> = (0..=28)
        .map(|i| {
            let a = start + (TAU - start * 1.2) * i as f32 / 28.0;
            c + vec2(a.cos(), -a.sin()) * r
        })
        .collect();
    p.add(Shape::line(pts.clone(), stroke));
    let tip = pts[0];
    p.line_segment([tip, tip + vec2(-3.2, -0.6)], stroke);
    p.line_segment([tip, tip + vec2(-0.2, -3.4)], stroke);
    // Hands: the long one sweeps back a little on hover.
    let a = TAU / 4.0 + t * 0.9;
    p.line_segment([c, c + vec2(a.cos(), -a.sin()) * 4.2], stroke);
    p.line_segment([c, c + vec2(2.8, 1.6)], stroke);
}

/// A small × for closing a panel.
pub fn draw_close(p: &egui::Painter, rect: Rect, ink: Color32, t: f32) {
    let c = rect.center();
    let s = 4.5 + t * 0.5;
    let stroke = Stroke::new(1.6, ink);
    p.line_segment([c + vec2(-s, -s), c + vec2(s, s)], stroke);
    p.line_segment([c + vec2(-s, s), c + vec2(s, -s)], stroke);
}

/// Two-to-four segments with a pill that slides to the chosen one.
/// `tone` paints the chosen segment's pill; it is ink everywhere in the app.
pub fn segmented(
    ui: &mut Ui,
    id: Id,
    labels: &[&str],
    selected: &mut usize,
    tips: &[&str],
) -> bool {
    let font = mono_bold(9.5);
    let galleys: Vec<_> = labels
        .iter()
        .map(|l| ui.fonts_mut(|f| f.layout_job(tracked(l, font.clone(), INK, 0.8))))
        .collect();
    let pad = vec2(7.5, 4.0);
    let inner = 2.0;
    let widths: Vec<f32> = galleys.iter().map(|g| g.size().x + 2.0 * pad.x).collect();
    let h = galleys[0].size().y + 2.0 * pad.y;
    let size = vec2(widths.iter().sum::<f32>() + 2.0 * inner, h + 2.0 * inner);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter().clone();
    painter.rect(
        rect,
        CornerRadius::same(255),
        SURFACE_300,
        Stroke::new(1.0, LINE),
        StrokeKind::Inside,
    );

    // Segment rects.
    let mut x = rect.left() + inner;
    let segs: Vec<Rect> = widths
        .iter()
        .map(|w| {
            let r = Rect::from_min_size(Pos2::new(x, rect.top() + inner), vec2(*w, h));
            x += w;
            r
        })
        .collect();

    let mut changed = false;
    let mut hovered = None;
    for (i, seg) in segs.iter().enumerate() {
        let resp = ui
            .interact(*seg, id.with(i), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let resp = match tips.get(i) {
            Some(t) if !t.is_empty() => resp.on_hover_text(*t),
            _ => resp,
        };
        if resp.hovered() {
            hovered = Some(i);
        }
        if resp.clicked() && *selected != i {
            *selected = i;
            changed = true;
        }
    }

    // The pill glides between segments.
    let target = segs[(*selected).min(segs.len() - 1)];
    let ctx = ui.ctx();
    let left = ctx.animate_value_with_time(id.with("l"), target.left(), motion(0.18));
    let right = ctx.animate_value_with_time(id.with("r"), target.right(), motion(0.18));
    if let Some(i) = hovered
        && i != *selected
    {
        painter.rect_filled(segs[i], CornerRadius::same(255), LINE);
    }
    let pill = Rect::from_x_y_ranges(left..=right, target.y_range());
    painter.rect_filled(pill, CornerRadius::same(255), INK);

    for (i, (seg, galley)) in segs.iter().zip(galleys).enumerate() {
        // Ink over the pill, muted elsewhere, mixed while it passes.
        let over = (seg.intersect(pill).width() / seg.width()).clamp(0.0, 1.0);
        let base = if hovered == Some(i) { INK } else { INK_MUTED };
        let color = lerp_color(base, ON_INK, over);
        painter.galley_with_override_text_color(seg.min + pad, galley, color);
    }
    changed
}

/// An on/off switch; the knob slides and the track fills with ink.
pub fn switch(ui: &mut Ui, on: &mut bool) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(40.0, 22.0), Sense::click());
    let resp_h = hover_t(ui, &resp);
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let t = ui
        .ctx()
        .animate_bool_with_time(resp.id.with("on"), *on, motion(0.16));
    let t = ease_out(t);
    let p = ui.painter();
    let track = lerp_color(SURFACE_300, INK, t);
    p.rect(
        rect,
        CornerRadius::same(255),
        track,
        Stroke::new(
            1.0,
            lerp_color(lerp_color(LINE_STRONG, INK_MUTED, resp_h), INK, t),
        ),
        StrokeKind::Inside,
    );
    let x = rect.left() + 11.0 + (rect.width() - 22.0) * t;
    let knob = lerp_color(INK_MUTED, ON_INK, t);
    p.circle_filled(Pos2::new(x, rect.center().y), 7.0 + resp_h * 0.6, knob);
    focus_ring(ui, &resp, rect, 11);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// `[-] 15 [+]` for a small whole number. Returns whether it changed.
pub fn stepper(ui: &mut Ui, v: &mut u32, range: std::ops::RangeInclusive<u32>) -> bool {
    let before = *v;
    let step_button = |ui: &mut Ui, plus: bool, enabled: bool| -> bool {
        let (rect, resp) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
        let h = if enabled { hover_t(ui, &resp) } else { 0.0 };
        let p = ui.painter();
        let ink = if enabled {
            lerp_color(INK_MUTED, INK, h)
        } else {
            LINE_STRONG
        };
        p.rect(
            rect,
            CornerRadius::same(7),
            lerp_color(SURFACE_300, LINE, h),
            Stroke::new(1.0, LINE),
            StrokeKind::Inside,
        );
        let c = rect.center();
        p.line_segment(
            [c - vec2(5.0, 0.0), c + vec2(5.0, 0.0)],
            Stroke::new(1.5, ink),
        );
        if plus {
            p.line_segment(
                [c - vec2(0.0, 5.0), c + vec2(0.0, 5.0)],
                Stroke::new(1.5, ink),
            );
        }
        enabled && resp.clicked()
    };
    ui.spacing_mut().item_spacing.x = 6.0;
    if step_button(ui, false, *v > *range.start()) {
        *v -= 1;
    }
    ui.add_sized(
        vec2(28.0, 28.0),
        egui::Label::new(
            egui::RichText::new(v.to_string())
                .font(mono_bold(14.0))
                .color(INK),
        ),
    );
    if step_button(ui, true, *v < *range.end()) {
        *v += 1;
    }
    *v != before
}

/// A key cap, as in `Ctrl Space`.
pub fn kbd(ui: &mut Ui, text: &str) {
    let galley = ui.fonts_mut(|f| f.layout_no_wrap(text.into(), mono(10.0), INK_MUTED));
    let size = galley.size() + vec2(12.0, 6.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter();
    p.rect(
        rect,
        CornerRadius::same(6),
        SURFACE_300,
        Stroke::new(1.0, LINE),
        StrokeKind::Inside,
    );
    // A 1 px lip under the cap.
    p.hline(
        rect.x_range().shrink(4.0),
        rect.bottom() + 0.5,
        Stroke::new(1.0, LINE_STRONG),
    );
    p.galley(rect.min + vec2(6.0, 3.0), galley, INK_MUTED);
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BadgeKind {
    Agent,
    You,
    Hold,
}

/// Compact frosted status pill shown inside the expanded bar.
pub fn badge(ui: &mut Ui, kind: BadgeKind) {
    let (words, accent) = match kind {
        BadgeKind::Agent => ("FLYING", VOLT),
        BadgeKind::You => ("YOURS", ICE),
        BadgeKind::Hold => ("HOLDING", ICE),
    };
    let galley = ui.fonts_mut(|f| f.layout_job(tracked(words, mono_bold(9.5), INK, 1.0)));
    let size = vec2(9.0 + 6.0 + 6.0 + galley.size().x + 9.0, 22.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let time = ui.input(|i| i.time) as f32;
    let breath = if reduced() {
        1.0
    } else {
        0.5 - 0.5 * (time * TAU / 1.6).cos()
    };
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(255), SURFACE_300);
    p.rect_stroke(
        rect,
        CornerRadius::same(255),
        Stroke::new(1.0, alpha(accent, 0.45)),
        StrokeKind::Inside,
    );
    let dot = Pos2::new(rect.left() + 9.0 + 3.0, rect.center().y);
    match kind {
        BadgeKind::Hold => {
            let ping = (time / 1.8).fract();
            p.circle_stroke(
                dot,
                2.6 + ping * 4.2,
                Stroke::new(1.1, alpha(ICE, 0.9 * (1.0 - ping))),
            );
            p.circle_filled(dot, 2.6, ICE);
            ui.ctx().request_repaint();
        }
        BadgeKind::Agent => {
            p.circle_filled(dot, 2.8, alpha(accent, 0.4 + 0.6 * breath));
            if !reduced() {
                ui.ctx().request_repaint();
            }
        }
        BadgeKind::You => {
            p.circle_filled(dot, 2.8, accent);
        }
    }
    p.galley(
        Pos2::new(
            rect.left() + 9.0 + 6.0 + 6.0,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        INK,
    );
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Pin {
    /// Behind us: an ice ring.
    Done,
    /// In flight: volt, with a radar ping.
    Now,
    /// Planned but not flown: a dashed ring.
    Next,
    /// Ended badly: a danger ring.
    Failed,
}

/// A waypoint pin, 14 × 18.
pub fn pin(ui: &mut Ui, pin: Pin) -> Rect {
    let (rect, _) = ui.allocate_exact_size(vec2(14.0, 18.0), Sense::hover());
    paint_pin(ui, rect.center(), pin);
    rect
}

pub fn paint_pin(ui: &Ui, c: Pos2, pin: Pin) {
    let p = ui.painter();
    match pin {
        Pin::Done => {
            p.circle_stroke(c, 5.0, Stroke::new(2.0, ICE));
        }
        Pin::Failed => {
            p.circle_stroke(c, 5.0, Stroke::new(2.0, DANGER));
        }
        Pin::Next => {
            let n = 10;
            for i in 0..n {
                let a0 = i as f32 / n as f32 * TAU;
                let a1 = a0 + TAU / n as f32 * 0.55;
                let pts: Vec<Pos2> = (0..=3)
                    .map(|k| {
                        let a = a0 + (a1 - a0) * k as f32 / 3.0;
                        c + vec2(a.cos(), a.sin()) * 5.0
                    })
                    .collect();
                p.add(Shape::line(pts, Stroke::new(1.5, LINE_STRONG)));
            }
        }
        Pin::Now => {
            if !reduced() {
                let time = ui.input(|i| i.time) as f32;
                let ping = (time / 1.4).fract();
                p.circle_stroke(
                    c,
                    5.0 + ping * 7.0,
                    Stroke::new(1.5, alpha(VOLT, 0.7 * (1.0 - ping))),
                );
                ui.ctx().request_repaint();
            }
            p.circle_filled(c, 6.5, alpha(VOLT, 0.18));
            p.circle_stroke(c, 5.0, Stroke::new(2.0, VOLT));
            p.circle_filled(c, 2.2, VOLT);
        }
    }
}

/// A turning arc: work is under way. Volt only while Wingmode has control.
pub fn spinner(ui: &mut Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
    let time = ui.input(|i| i.time) as f32;
    let c = rect.center();
    let p = ui.painter();
    p.circle_stroke(c, 6.0, Stroke::new(2.0, alpha(color, 0.15)));
    let start = time * TAU * 0.9;
    let sweep = TAU * (0.22 + 0.12 * (time * 2.1).sin().abs());
    let pts: Vec<Pos2> = (0..=16)
        .map(|i| {
            let a = start + sweep * i as f32 / 16.0;
            c + vec2(a.cos(), a.sin()) * 6.0
        })
        .collect();
    p.add(Shape::line(pts, Stroke::new(2.0, color)));
    ui.ctx().request_repaint();
}

/// The part of the window under the command bar.
pub fn card_frame() -> egui::Frame {
    egui::Frame::new().inner_margin(Margin {
        left: 16,
        right: 16,
        top: 12,
        bottom: 14,
    })
}

pub fn section_caption(ui: &mut Ui, text: &str, color: Color32) {
    ui.label(tracked(&text.to_uppercase(), mono_bold(10.0), color, 1.2));
}

pub fn heading(ui: &mut Ui, text: &str) {
    ui.label(
        egui::RichText::new(text.to_uppercase())
            .font(display_font(13.0))
            .color(INK),
    );
}

pub fn readout(ui: &mut Ui, text: &str) {
    ui.label(egui::RichText::new(text).font(mono(12.0)).color(INK_MUTED));
}

pub fn body(ui: &mut Ui, text: &str) {
    ui.label(egui::RichText::new(text).font(sans(14.0)).color(INK_MUTED));
}

pub fn note(ui: &mut Ui, text: &str, bad: bool) {
    ui.label(egui::RichText::new(text).font(sans(12.5)).color(if bad {
        DANGER
    } else {
        INK_MUTED
    }));
}

/// One row of a detail list: a caption column, then the value.
pub fn detail_row(ui: &mut Ui, caption: &str, value: impl FnOnce(&mut Ui)) {
    ui.horizontal_top(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(84.0, 18.0), Sense::hover());
        let g = ui.fonts_mut(|f| {
            f.layout_job(tracked(
                &caption.to_uppercase(),
                mono_bold(10.5),
                INK_MUTED,
                1.2,
            ))
        });
        ui.painter().galley(
            Pos2::new(rect.left(), rect.center().y - g.size().y / 2.0),
            g,
            INK_MUTED,
        );
        ui.vertical(|ui| {
            ui.set_width(ui.available_width());
            value(ui);
        });
    });
}

/// A hairline across the card.
pub fn rule(ui: &mut Ui) {
    let r = ui.available_rect_before_wrap();
    let (rect, _) = ui.allocate_exact_size(vec2(r.width(), 1.0), Sense::hover());
    ui.painter()
        .hline(rect.x_range(), rect.center().y, Stroke::new(1.0, LINE));
}

/// A row that lights up under the pointer, for lists. Returns the click response.
pub fn list_row(ui: &mut Ui, id: Id, selected: bool, add: impl FnOnce(&mut Ui)) -> Response {
    let where_ = ui.available_rect_before_wrap();
    let shape = ui.painter().add(Shape::Noop);
    let inner = egui::Frame::new()
        .inner_margin(Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.set_width(where_.width() - 20.0);
            add(ui)
        });
    let rect = inner.response.rect;
    let resp = ui
        .interact(rect, id, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let h = hover_t(ui, &resp).max(ui.ctx().animate_bool_with_time(
        id.with("sel"),
        selected,
        quick(),
    ));
    ui.painter().set(
        shape,
        Shape::rect_filled(rect, CornerRadius::same(9), alpha(SURFACE_300, h)),
    );
    resp
}

/// A text field in the brand's frame: surface fill, line border, ice when focused.
pub fn field(ui: &mut Ui, edit: egui::TextEdit<'_>) -> Response {
    let back = ui.painter().add(Shape::Noop);
    let r = ui.add(
        edit.frame(egui::Frame::new().inner_margin(Margin::symmetric(12, 11)))
            .align(egui::Align2::LEFT_CENTER),
    );
    let t = ui
        .ctx()
        .animate_bool_with_time(r.id.with("focus"), r.has_focus(), quick());
    let h = hover_t(ui, &r);
    let stroke = lerp_color(lerp_color(LINE, LINE_STRONG, h), ICE, t);
    ui.painter().set(
        back,
        egui::epaint::RectShape::new(
            r.rect,
            CornerRadius::same(10),
            SURFACE_300,
            Stroke::new(1.0 + t * 0.5, stroke),
            StrokeKind::Inside,
        ),
    );
    r
}

/// The approve button's words for a hold.
pub fn verb(class: RiskClass) -> &'static str {
    match class {
        RiskClass::Send => "Send",
        RiskClass::Delete => "Delete for good",
        RiskClass::Pay => "Pay",
        RiskClass::Run => "Run it",
        RiskClass::Secret | RiskClass::Safe => "Continue",
    }
}

pub fn class_word(class: RiskClass) -> &'static str {
    match class {
        RiskClass::Send => "Sends something",
        RiskClass::Delete => "Deletes for good",
        RiskClass::Pay => "Spends money",
        RiskClass::Run => "Runs a command",
        RiskClass::Secret => "Types into a password field",
        RiskClass::Safe => "Safe",
    }
}

/// "just now", "4 min ago", "3 h ago", "yesterday", "5 days ago".
pub fn ago(ms: i64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(ms);
    let s = (now - ms).max(0) / 1000;
    match s {
        0..60 => "just now".into(),
        60..3600 => format!("{} min ago", s / 60),
        3600..86_400 => format!("{} h ago", s / 3600),
        86_400..172_800 => "yesterday".into(),
        _ => format!("{} days ago", s / 86_400),
    }
}
