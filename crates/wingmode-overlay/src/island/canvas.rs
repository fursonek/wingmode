//! Drawing in logical pixels: shapes, glows and text, faded and moved as one.

use std::f32::consts::TAU;

use tiny_skia::{
    Color, FillRule, GradientStop, LineCap, LineJoin, Mask, Paint, Path, PathBuilder, Pixmap,
    Point, PremultipliedColorU8, RadialGradient, SpreadMode, Stroke, Transform,
};
use wingmode_theme::Rgb;

use crate::text::Face;

pub(super) fn col(c: Rgb, a: f32) -> Color {
    Color::from_rgba8(c.0, c.1, c.2, (a.clamp(0.0, 1.0) * 255.0).round() as u8)
}

pub(super) fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

pub(super) fn rrect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    if w <= 0.1 || h <= 0.1 {
        return None;
    }
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    let k = 0.552_284_8 * r;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

pub(super) fn circle_path(cx: f32, cy: f32, r: f32) -> Option<Path> {
    rrect(cx - r, cy - r, r * 2.0, r * 2.0, r)
}

pub(super) fn arc_path(cx: f32, cy: f32, r: f32, a0: f32, a1: f32) -> Option<Path> {
    let n = (((a1 - a0).abs() / TAU) * 64.0).ceil().max(2.0) as usize;
    let mut pb = PathBuilder::new();
    for i in 0..=n {
        let a = a0 + (a1 - a0) * i as f32 / n as f32;
        let (x, y) = (cx + r * a.cos(), cy + r * a.sin());
        if i == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    pb.finish()
}

/// Draws in logical coordinates: scale, an offset for entrances, an alpha for fades, and the
/// island's shape as a clip.
pub(super) struct Cv<'a> {
    pub pm: &'a mut Pixmap,
    pub s: f32,
    pub ox: f32,
    pub oy: f32,
    pub alpha: f32,
    pub clip: Option<&'a Mask>,
}

impl Cv<'_> {
    pub fn tf(&self) -> Transform {
        Transform::from_row(self.s, 0.0, 0.0, self.s, self.ox * self.s, self.oy * self.s)
    }
    pub fn paint(&self, c: Rgb, a: f32) -> Paint<'static> {
        let mut p = Paint::default();
        p.set_color(col(c, a * self.alpha));
        p.anti_alias = true;
        p
    }
    pub fn fill(&mut self, path: &Path, c: Rgb, a: f32) {
        if a * self.alpha <= 0.003 {
            return;
        }
        let p = self.paint(c, a);
        let tf = self.tf();
        self.pm
            .fill_path(path, &p, FillRule::Winding, tf, self.clip);
    }
    pub fn stroke(&mut self, path: &Path, c: Rgb, a: f32, width: f32) {
        if a * self.alpha <= 0.003 {
            return;
        }
        let p = self.paint(c, a);
        let st = Stroke {
            width,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        let tf = self.tf();
        self.pm.stroke_path(path, &p, &st, tf, self.clip);
    }
    #[allow(clippy::too_many_arguments)]
    pub fn rrect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c: Rgb, a: f32) {
        if let Some(p) = rrect(x, y, w, h, r) {
            self.fill(&p, c, a);
        }
    }
    pub fn circle(&mut self, cx: f32, cy: f32, r: f32, c: Rgb, a: f32) {
        if let Some(p) = circle_path(cx, cy, r) {
            self.fill(&p, c, a);
        }
    }
    pub fn ring(&mut self, cx: f32, cy: f32, r: f32, c: Rgb, a: f32, width: f32) {
        if let Some(p) = circle_path(cx, cy, r) {
            self.stroke(&p, c, a, width);
        }
    }
    /// Light or shadow around a rounded box `(x, y, w, h)`, fading out over `reach`. It goes
    /// under the box, which is drawn over it afterwards.
    pub fn halo(&mut self, at: (f32, f32, f32, f32), r: f32, reach: f32, c: Rgb, a: f32) {
        let (s, a) = (self.s, a * self.alpha);
        let (hw, hh) = (at.2 * s / 2.0, at.3 * s / 2.0);
        let (cx, cy) = ((at.0 + self.ox) * s + hw, (at.1 + self.oy) * s + hh);
        let (r, reach) = ((r * s).min(hw).min(hh), reach * s);
        let (pw, ph) = (self.pm.width() as usize, self.pm.height() as usize);
        let first = |v: f32| v.floor().max(0.0) as usize;
        let rows = first(cy - hh - reach)..ph.min((cy + hh + reach).ceil() as usize);
        let cols = first(cx - hw - reach)..pw.min((cx + hw + reach).ceil() as usize);
        // Whole pixels this deep inside are covered by the box.
        let inside = -14.0 * s;
        let px = self.pm.pixels_mut();
        for y in rows {
            let dy = (y as f32 + 0.5 - cy).abs() - hh + r;
            for x in cols.clone() {
                let dx = (x as f32 + 0.5 - cx).abs() - hw + r;
                let out = (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt();
                let d = out + dx.max(dy).min(0.0) - r;
                if d >= reach || d < inside {
                    continue;
                }
                let fade = 1.0 - d.max(0.0) / reach;
                let k = a * fade * fade * fade;
                let under = &mut px[y * pw + x];
                let mix = |new: u8, old: u8| {
                    (f32::from(new) * k + f32::from(old) * (1.0 - k) + 0.5) as u8
                };
                let alpha = mix(255, under.alpha());
                if let Some(p) = PremultipliedColorU8::from_rgba(
                    mix(c.0, under.red()).min(alpha),
                    mix(c.1, under.green()).min(alpha),
                    mix(c.2, under.blue()).min(alpha),
                    alpha,
                ) {
                    *under = p;
                }
            }
        }
    }
    pub fn glow(&mut self, cx: f32, cy: f32, r: f32, c: Rgb, a: f32) {
        let a = a * self.alpha;
        if a <= 0.003 || r <= 0.5 {
            return;
        }
        let stops = vec![
            GradientStop::new(0.0, col(c, a)),
            GradientStop::new(0.45, col(c, a * 0.45)),
            GradientStop::new(1.0, col(c, 0.0)),
        ];
        let Some(shader) = RadialGradient::new(
            Point::from_xy(cx, cy),
            0.0,
            Point::from_xy(cx, cy),
            r,
            stops,
            SpreadMode::Pad,
            Transform::identity(),
        ) else {
            return;
        };
        let p = Paint {
            shader,
            anti_alias: true,
            ..Paint::default()
        };
        if let Some(path) = circle_path(cx, cy, r) {
            let tf = self.tf();
            self.pm
                .fill_path(&path, &p, FillRule::Winding, tf, self.clip);
        }
    }

    /// Text with a colour per logical x (for shimmers); returns the advance.
    pub fn text_by(
        &mut self,
        f: &Face,
        s: &str,
        x: f32,
        baseline: f32,
        color: &dyn Fn(f32) -> (Rgb, f32),
    ) -> f32 {
        let (zoom, ox, alpha) = (self.s, self.ox, self.alpha);
        let at = ((x + ox) * zoom, (baseline + self.oy) * zoom);
        let went = f.draw(self.pm, self.clip, s, at, zoom, &|px| {
            let (c, a) = color(px / zoom - ox);
            (c, a * alpha)
        });
        went / zoom
    }
    pub fn text(&mut self, f: &Face, s: &str, x: f32, baseline: f32, c: Rgb, a: f32) -> f32 {
        self.text_by(f, s, x, baseline, &|_| (c, a))
    }
}

/// Baseline that centres a font's capitals on `cy`.
pub(super) fn mid(f: &Face, cy: f32) -> f32 {
    cy + f.px * 0.36
}
