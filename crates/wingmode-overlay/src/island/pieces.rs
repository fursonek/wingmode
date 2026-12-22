//! What the cards are put together from: keys, icons, the voice meter, buttons, the step line.

use tiny_skia::{Path, PathBuilder};
use wingmode_theme::Rgb;

use super::canvas::{Cv, ease_out, mid, rrect};
use super::groups::Pen;
use super::{IslandHit, KEY_BG, MAX_W, RED, VOLT, WHITE};
use crate::text::Face;

pub(super) fn hint_width(keys: &str) -> f32 {
    let t = Face::sans(13.5);
    let k = Face::sans(11.0);
    let keys_w: f32 = keys
        .split('+')
        .map(|p| k.width(p.trim()) + 16.0 + 4.0)
        .sum();
    (44.0
        + t.width("Hold")
        + 8.0
        + keys_w
        + 4.0
        + t.width("and talk")
        + 14.0
        + 3.0 * 30.0
        + 2.0 * 4.0
        + 6.0)
        .min(MAX_W)
}

pub(super) fn keycap(cv: &mut Cv, label: &str, x: f32, cy: f32) -> f32 {
    let f = Face::sans(11.0);
    let w = f.width(label) + 16.0;
    cv.rrect(x, cy - 10.5, w, 21.0, 7.0, KEY_BG, 1.0);
    if let Some(p) = rrect(x + 0.25, cy - 10.25, w - 0.5, 20.5, 6.8) {
        cv.stroke(&p, WHITE, 0.16, 0.5);
    }
    cv.rrect(x + 2.0, cy + 9.0, w - 4.0, 1.0, 0.5, Rgb(0, 0, 0), 0.5);
    cv.text(&f, label, x + 8.0, mid(&f, cy), WHITE, 0.92);
    w
}

/// A round icon button; returns its hit rect.
pub(super) fn icon_btn(cv: &mut Cv, cx: f32, cy: f32, r: f32, hovered: bool, bg: Rgb, bg_a: f32) {
    let a = if hovered { (bg_a + 0.1).min(1.0) } else { bg_a };
    cv.circle(cx, cy, r * if hovered { 1.06 } else { 1.0 }, bg, a);
}

pub(super) fn icon_keyboard(cv: &mut Cv, cx: f32, cy: f32, c: Rgb, a: f32) {
    if let Some(p) = rrect(cx - 7.5, cy - 4.8, 15.0, 9.6, 2.2) {
        cv.stroke(&p, c, a, 1.4);
    }
    for (dx, dy) in [(-4.2, -1.6), (-0.7, -1.6), (2.8, -1.6)] {
        cv.rrect(cx + dx - 0.6, cy + dy - 0.6, 1.4, 1.2, 0.4, c, a);
    }
    let mut pb = PathBuilder::new();
    pb.move_to(cx - 3.2, cy + 2.0);
    pb.line_to(cx + 3.2, cy + 2.0);
    if let Some(p) = pb.finish() {
        cv.stroke(&p, c, a, 1.4);
    }
}

pub(super) fn icon_history(cv: &mut Cv, cx: f32, cy: f32, c: Rgb, a: f32) {
    cv.ring(cx, cy, 5.6, c, a, 1.4);
    let mut pb = PathBuilder::new();
    pb.move_to(cx, cy - 3.2);
    pb.line_to(cx, cy + 0.3);
    pb.line_to(cx + 2.4, cy + 1.8);
    if let Some(p) = pb.finish() {
        cv.stroke(&p, c, a, 1.4);
    }
}

pub(super) fn icon_settings(cv: &mut Cv, cx: f32, cy: f32, c: Rgb, a: f32) {
    let mut pb = PathBuilder::new();
    pb.move_to(cx - 5.5, cy - 2.6);
    pb.line_to(cx + 5.5, cy - 2.6);
    pb.move_to(cx - 5.5, cy + 2.6);
    pb.line_to(cx + 5.5, cy + 2.6);
    if let Some(p) = pb.finish() {
        cv.stroke(&p, c, a, 1.4);
    }
    for (dx, dy) in [(-2.0, -2.6), (2.2, 2.6)] {
        cv.circle(cx + dx, cy + dy, 2.1, KEY_BG, 1.0);
        cv.ring(cx + dx, cy + dy, 2.1, c, a, 1.4);
    }
}

pub(super) fn icon_mic(cv: &mut Cv, cx: f32, cy: f32, c: Rgb, a: f32) {
    if let Some(p) = rrect(cx - 2.6, cy - 6.0, 5.2, 8.4, 2.6) {
        cv.stroke(&p, c, a, 1.6);
    }
    let mut pb = PathBuilder::new();
    pb.move_to(cx - 5.2, cy - 0.6);
    pb.cubic_to(cx - 5.2, cy + 4.8, cx + 5.2, cy + 4.8, cx + 5.2, cy - 0.6);
    pb.move_to(cx, cy + 3.6);
    pb.line_to(cx, cy + 6.4);
    if let Some(p) = pb.finish() {
        cv.stroke(&p, c, a, 1.6);
    }
}

pub(super) fn icon_up(cv: &mut Cv, cx: f32, cy: f32, c: Rgb, a: f32) {
    let mut pb = PathBuilder::new();
    pb.move_to(cx, cy + 5.5);
    pb.line_to(cx, cy - 5.5);
    pb.move_to(cx - 4.6, cy - 1.0);
    pb.line_to(cx, cy - 5.5);
    pb.line_to(cx + 4.6, cy - 1.0);
    if let Some(p) = pb.finish() {
        cv.stroke(&p, c, a, 2.0);
    }
}

pub(super) fn icon_x(cv: &mut Cv, cx: f32, cy: f32, c: Rgb, a: f32) {
    let mut pb = PathBuilder::new();
    pb.move_to(cx - 4.0, cy - 4.0);
    pb.line_to(cx + 4.0, cy + 4.0);
    pb.move_to(cx + 4.0, cy - 4.0);
    pb.line_to(cx - 4.0, cy + 4.0);
    if let Some(p) = pb.finish() {
        cv.stroke(&p, c, a, 1.7);
    }
}

pub(super) fn check_path(cx: f32, cy: f32, k: f32, t: f32) -> Option<Path> {
    // The check draws itself: t 0..1 along its two strokes.
    let pts: [(f32, f32); 3] = [(-4.6, 0.4), (-1.4, 3.6), (4.8, -3.4)];
    let l1 = (pts[1].0 - pts[0].0).hypot(pts[1].1 - pts[0].1);
    let l2 = (pts[2].0 - pts[1].0).hypot(pts[2].1 - pts[1].1);
    let mut d = t.clamp(0.0, 1.0) * (l1 + l2);
    if d <= 0.01 {
        return None;
    }
    let mut pb = PathBuilder::new();
    pb.move_to(cx + pts[0].0 * k, cy + pts[0].1 * k);
    let f1 = (d / l1).min(1.0);
    pb.line_to(
        cx + (pts[0].0 + (pts[1].0 - pts[0].0) * f1) * k,
        cy + (pts[0].1 + (pts[1].1 - pts[0].1) * f1) * k,
    );
    d -= l1;
    if d > 0.0 {
        let f2 = (d / l2).min(1.0);
        pb.line_to(
            cx + (pts[1].0 + (pts[2].0 - pts[1].0) * f2) * k,
            cy + (pts[1].1 + (pts[2].1 - pts[1].1) * f2) * k,
        );
    }
    pb.finish()
}

/// A small voice meter: bars that move with `level`.
#[allow(clippy::too_many_arguments)]
pub(super) fn wave(
    cv: &mut Cv,
    x: f32,
    cy: f32,
    bars: usize,
    h: f32,
    level: f32,
    time: f32,
    c: Rgb,
    a: f32,
) -> f32 {
    let bw = 3.0;
    let gap = 2.5;
    for j in 0..bars {
        let jf = j as f32;
        let n = ((time * (6.0 + (j % 3) as f32) + jf * 1.9).sin() * (time * 3.7 + jf * 0.7).cos())
            .abs();
        let v = (0.14 + 0.86 * (level * (0.35 + 0.75 * n)).min(1.0)).clamp(0.14, 1.0);
        let bh = (h * v).max(3.0);
        cv.rrect(x + jf * (bw + gap), cy - bh / 2.0, bw, bh, 1.5, c, a);
    }
    bars as f32 * (bw + gap) - gap
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Btn {
    Primary,
    Soft,
    Ghost,
    Danger,
}

const BUTTON_H: f32 = 32.0;

pub(super) fn button_width(label: &str) -> f32 {
    Face::bold(13.0).width(label) + 28.0
}

/// A button and what it is for; returns its width. Dimmed ones cannot be meant yet.
pub(super) fn button(
    p: &mut Pen,
    id: IslandHit,
    label: &str,
    x: f32,
    y: f32,
    kind: Btn,
    dim: bool,
) -> f32 {
    let f = Face::bold(13.0);
    let (w, h) = (button_width(label), BUTTON_H);
    let hovered = p.hovers(id);
    let (bg, bg_a, ink, ink_a) = match kind {
        Btn::Primary => (WHITE, 1.0, Rgb(0, 0, 0), 1.0),
        Btn::Danger => (RED, 1.0, Rgb(0x14, 0x04, 0x02), 1.0),
        Btn::Soft => (KEY_BG, if hovered { 1.0 } else { 0.92 }, WHITE, 0.95),
        Btn::Ghost if hovered => (WHITE, 0.08, WHITE, 1.0),
        Btn::Ghost => (WHITE, 0.0, WHITE, 0.62),
    };
    let a = if dim { 0.45 } else { 1.0 };
    let grow = if hovered && kind != Btn::Ghost {
        1.0
    } else {
        0.0
    };
    let around = (x - grow, y - grow, w + grow * 2.0, h + grow * 2.0);
    let (bx, by, bw, bh) = around;
    p.cv.rrect(bx, by, bw, bh, bh / 2.0, bg, bg_a * a);
    let base = mid(&f, y + h / 2.0);
    p.cv.text(&f, label, x + 14.0, base, ink, ink_a * a);
    p.hit(id, (x, y, w, h));
    w
}

pub(super) struct Step<'a> {
    pub now: &'a str,
    /// The one that is leaving, `age` seconds after the new one came.
    pub before: Option<&'a str>,
    pub age: f32,
}

/// The flight's step line: the new step slides up from below, the old one leaves upward.
pub(super) fn step_line(
    cv: &mut Cv,
    f: &Face,
    step: Step,
    (x, cy): (f32, f32),
    max_w: f32,
    time: f32,
) {
    let t = ease_out(step.age / 0.55);
    let base = mid(f, cy);
    if let Some(before) = step.before
        && t < 1.0
    {
        let before = f.fit(before, max_w);
        let a = (1.0 - t * 1.6).max(0.0);
        cv.text(f, &before, x, base - 14.0 * t, WHITE, a);
    }
    let now = f.fit(step.now, max_w);
    // A soft highlight sweeps across the step while it is being worked on.
    let sweep = (time % 2.4) / 2.4 * (max_w + 160.0) - 80.0;
    cv.text_by(f, &now, x, base + 14.0 * (1.0 - t), &|gx| {
        let d = ((gx - x) - sweep).abs();
        let k = (1.0 - d / 60.0).max(0.0) * 0.6;
        let toward = |v: u8| (255.0 + (f32::from(v) - 255.0) * k) as u8;
        (Rgb(toward(VOLT.0), 255, toward(VOLT.2)), t.max(0.05))
    });
}
