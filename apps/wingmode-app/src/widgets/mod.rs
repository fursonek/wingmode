//! The app's own widgets, painted to the brand. Every change eases instead of snapping, and each
//! says its name to a screen reader.

mod icons;
mod motion;
mod picture;

use std::f32::consts::TAU;

use egui::{
    Color32, CornerRadius, Id, Margin, Pos2, Rect, Response, Role, Sense, Shape, Stroke,
    StrokeKind, Ui, WidgetInfo, text::LayoutJob, vec2,
};

use crate::style::*;

pub use self::icons::*;
pub use self::motion::*;
pub use self::picture::island_picture;

/// What a screen reader says about a painted control.
pub fn name_it(resp: &Response, role: Role, name: &str) {
    resp.widget_info(|| WidgetInfo::labeled(role, true, name));
}

/// The same, for one that is chosen or on.
fn name_choice(resp: &Response, role: Role, on: bool, name: &str) {
    resp.widget_info(|| WidgetInfo::selected(role, true, on, name));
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

/// The room beside a small button's words. A bare one lines its words up with an edge by
/// reaching this far over it.
pub const BUTTON_PAD: f32 = 11.0;

/// A pill button.
pub fn button(ui: &mut Ui, text: &str, style: ButtonStyle) -> Response {
    button_sized(ui, text, style, 34.0)
}

pub fn small_button(ui: &mut Ui, text: &str, style: ButtonStyle) -> Response {
    button_sized(ui, text, style, 28.0)
}

fn button_sized(ui: &mut Ui, text: &str, style: ButtonStyle, height: f32) -> Response {
    let font = sans_bold(if height < 32.0 { 12.5 } else { 13.5 });
    let galley = ui.fonts_mut(|f| f.layout_no_wrap(text.into(), font, INK));
    let pad = if height < 32.0 { BUTTON_PAD } else { 14.0 };
    let size = vec2(galley.size().x + 2.0 * pad, height);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    name_it(&resp, Role::Button, text);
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
    let radius = CornerRadius::same(255);
    let painter = ui.painter();
    painter.rect(rect_drawn, radius, fill, stroke, StrokeKind::Inside);
    painter.galley_with_override_text_color(rect_drawn.center() - galley.size() / 2.0, galley, ink);
    focus_ring(ui, &resp, rect, 20);
    resp
}

/// A round button with an icon, which `draw` paints in the given ink.
pub fn icon_button(
    ui: &mut Ui,
    tip: &str,
    draw: impl FnOnce(&egui::Painter, Rect, Color32, f32),
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
    let resp = resp
        .on_hover_text(tip)
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    name_it(&resp, Role::Button, tip);
    let h = hover_t(ui, &resp);
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(13), alpha(SURFACE_300, h));
    draw(painter, rect, lerp_color(INK_MUTED, INK, h), h);
    focus_ring(ui, &resp, rect, 13);
    resp
}

/// A few choices in one track, with a pill that slides to the chosen one.
pub fn segmented(ui: &mut Ui, id: Id, labels: &[&str], selected: &mut usize) -> bool {
    let galleys: Vec<_> = labels
        .iter()
        .map(|l| ui.fonts_mut(|f| f.layout_no_wrap((*l).into(), sans_bold(12.5), INK)))
        .collect();
    let pad = vec2(if labels.len() > 5 { 9.0 } else { 12.0 }, 5.5);
    let inner = 3.0;
    let widths: Vec<f32> = galleys.iter().map(|g| g.size().x + 2.0 * pad.x).collect();
    let h = galleys[0].size().y + 2.0 * pad.y;
    let size = vec2(widths.iter().sum::<f32>() + 2.0 * inner, h + 2.0 * inner);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter().clone();
    painter.rect(
        rect,
        CornerRadius::same(255),
        SURFACE_100,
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
        name_choice(&resp, Role::RadioButton, *selected == i, labels[i]);
        focus_ring(ui, &resp, *seg, 14);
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
pub fn switch(ui: &mut Ui, name: &str, on: &mut bool) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(40.0, 22.0), Sense::click());
    let resp_h = hover_t(ui, &resp);
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    name_choice(&resp, Role::Switch, *on, name);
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

/// A shortcut as key caps, `Ctrl+Space` as two of them.
pub fn keycaps(ui: &mut Ui, label: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for k in label.split('+') {
            kbd(ui, k);
        }
    });
}

/// A key cap, as in `Ctrl`.
fn kbd(ui: &mut Ui, text: &str) {
    let galley = ui.fonts_mut(|f| f.layout_no_wrap(text.into(), mono(10.0), INK_MUTED));
    let size = galley.size() + vec2(12.0, 6.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter();
    p.rect(
        rect,
        CornerRadius::same(8),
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

/// How something stands.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Sign {
    Good,
    /// Nothing to say either way: a plan, a note.
    Open,
    /// Stopped before the end.
    Halt,
    Bad,
}

/// A round sign: a check, an empty ring, a dash or a cross.
pub fn sign(ui: &mut Ui, sign: Sign) {
    let (rect, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
    let c = rect.center();
    let p = ui.painter();
    let (color, word) = match sign {
        Sign::Good => (OK, "Good"),
        Sign::Open => (INK_MUTED, "Note"),
        Sign::Halt => (AMBER, "Stopped"),
        Sign::Bad => (DANGER, "Failed"),
    };
    ui.interact(rect, ui.next_auto_id(), Sense::hover())
        .widget_info(|| WidgetInfo::labeled(Role::Label, true, word));
    let line = Stroke::new(1.7, color);
    if sign == Sign::Open {
        p.circle_stroke(c, 4.5, line);
        return;
    }
    p.circle_filled(c, 10.0, alpha(color, 0.14));
    match sign {
        Sign::Good => check(p, c, color),
        Sign::Bad => {
            p.line_segment([c + vec2(-2.9, -2.9), c + vec2(2.9, 2.9)], line);
            p.line_segment([c + vec2(-2.9, 2.9), c + vec2(2.9, -2.9)], line);
        }
        _ => {
            p.line_segment([c + vec2(-3.4, 0.0), c + vec2(3.4, 0.0)], line);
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

/// The name of a group of settings.
pub fn caption(ui: &mut Ui, text: &str) {
    ui.label(egui::RichText::new(text).font(sans_bold(13.5)).color(INK));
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

/// A hairline across the card.
pub fn rule(ui: &mut Ui) {
    let r = ui.available_rect_before_wrap();
    let (rect, _) = ui.allocate_exact_size(vec2(r.width(), 1.0), Sense::hover());
    ui.painter()
        .hline(rect.x_range(), rect.center().y, Stroke::new(1.0, LINE));
}

/// A line of text with an arrow that turns down when what it hides is `open`. A click opens and
/// closes it. True when it does.
pub fn disclosure(ui: &mut Ui, id: Id, text: &str, open: &mut bool) -> bool {
    let galley = ui.fonts_mut(|f| f.layout_no_wrap(text.into(), sans_bold(13.5), INK));
    let size = vec2(ui.available_width(), 24.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let resp = ui
        .interact(rect, id, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if resp.clicked() {
        *open = !*open;
    }
    name_choice(&resp, Role::DisclosureTriangle, *open, text);
    let ink = lerp_color(INK_MUTED, INK, hover_t(ui, &resp));
    let t = ui
        .ctx()
        .animate_bool_with_time(id.with("open"), *open, quick());
    let turn = egui::emath::Rot2::from_angle(t * TAU / 4.0);
    let c = Pos2::new(rect.right() - 9.0, rect.center().y);
    let arrow = [vec2(-2.0, -4.0), vec2(2.0, 0.0), vec2(-2.0, 4.0)];
    let p = ui.painter();
    p.add(Shape::line(
        arrow.map(|d| c + turn * d).to_vec(),
        Stroke::new(1.6, ink),
    ));
    let at = Pos2::new(rect.left(), rect.center().y - galley.size().y / 2.0);
    p.galley_with_override_text_color(at, galley, INK);
    focus_ring(ui, &resp, rect, 8);
    resp.clicked()
}

/// A row that lights up under the pointer, for lists. Returns the click response.
pub fn list_row(
    ui: &mut Ui,
    id: Id,
    name: &str,
    selected: bool,
    add: impl FnOnce(&mut Ui),
) -> Response {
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
    name_choice(&resp, Role::ListBoxOption, selected, name);
    let on = ui
        .ctx()
        .animate_bool_with_time(id.with("sel"), selected, quick());
    let lit = (hover_t(ui, &resp) * 0.05).max(on * 0.07);
    ui.painter().set(
        shape,
        Shape::rect_filled(rect, CornerRadius::same(11), alpha(INK, lit)),
    );
    focus_ring(ui, &resp, rect, 11);
    resp
}

/// One of several choices, with room for what it is and what it costs. Returns the click
/// response.
pub fn choice_row(
    ui: &mut Ui,
    id: Id,
    chosen: bool,
    name: &str,
    note: &str,
    right: &str,
) -> Response {
    list_row(ui, id, name, chosen, |ui| {
        ui.horizontal(|ui| {
            let (dot, _) = ui.allocate_exact_size(vec2(16.0, 18.0), Sense::hover());
            let t = ui
                .ctx()
                .animate_bool_with_time(id.with("dot"), chosen, quick());
            let p = ui.painter();
            p.circle_stroke(
                dot.center(),
                6.0,
                Stroke::new(1.5, lerp_color(LINE_STRONG, INK, t)),
            );
            p.circle_filled(dot.center(), 3.2 * t, INK);
            ui.label(egui::RichText::new(name).font(sans_bold(13.0)).color(INK));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(egui::RichText::new(right).font(mono(11.0)).color(INK_MUTED));
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(note).font(sans(12.0)).color(INK_MUTED),
                        )
                        .truncate(),
                    );
                });
            });
        });
    })
}

/// A word in a pill: with a × when it is `there`, with a + when it could be added. Returns
/// whether it was clicked.
pub fn chip(ui: &mut Ui, text: &str, there: bool) -> bool {
    let galley = ui.fonts_mut(|f| {
        let mut job = LayoutJob::simple_singleline(text.into(), sans(12.5), INK);
        job.wrap = egui::text::TextWrapping::truncate_at_width(220.0);
        f.layout_job(job)
    });
    let size = vec2(galley.size().x + 38.0, 26.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    name_choice(&resp, Role::CheckBox, there, text);
    let h = hover_t(ui, &resp);
    let p = ui.painter();
    let (fill, line) = if there {
        (lerp_color(SURFACE_200, LINE, h), LINE_STRONG)
    } else {
        (alpha(LINE, h), LINE)
    };
    p.rect(
        rect,
        CornerRadius::same(255),
        fill,
        Stroke::new(1.0, line),
        StrokeKind::Inside,
    );
    let ink = if there {
        INK
    } else {
        lerp_color(INK_MUTED, INK, h)
    };
    p.galley_with_override_text_color(
        Pos2::new(rect.left() + 12.0, rect.center().y - galley.size().y / 2.0),
        galley,
        ink,
    );
    let c = Pos2::new(rect.right() - 14.0, rect.center().y);
    let st = Stroke::new(1.4, lerp_color(INK_MUTED, INK, h));
    if there {
        p.line_segment([c + vec2(-3.0, -3.0), c + vec2(3.0, 3.0)], st);
        p.line_segment([c + vec2(-3.0, 3.0), c + vec2(3.0, -3.0)], st);
    } else {
        p.line_segment([c + vec2(-3.5, 0.0), c + vec2(3.5, 0.0)], st);
        p.line_segment([c + vec2(0.0, -3.5), c + vec2(0.0, 3.5)], st);
    }
    focus_ring(ui, &resp, rect, 13);
    resp.clicked()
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
            SURFACE_100,
            Stroke::new(1.0 + t * 0.5, stroke),
            StrokeKind::Inside,
        ),
    );
    r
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
