//! The Wingmode mark (two darts in echelon) and the app icon, drawn with tiny-skia from the
//! geometry in `brand/assets/Logos/wingmode-mark.svg` (a 100-unit grid).

use tiny_skia::{
    BlendMode, Color, FillRule, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform,
};
use wingmode_theme::{Rgb, night};

const LEAD: [(f32, f32); 4] = [(7.0, 7.0), (65.0, 30.2), (42.96, 42.96), (30.2, 65.0)];
/// The wingman flies 28 units behind and to the right of the lead.
const WING: [(f32, f32); 4] = [(35.0, 35.0), (93.0, 58.2), (70.96, 70.96), (58.2, 93.0)];

fn dart(points: &[(f32, f32); 4]) -> tiny_skia::Path {
    let mut pb = PathBuilder::new();
    pb.move_to(points[0].0, points[0].1);
    for p in &points[1..] {
        pb.line_to(p.0, p.1);
    }
    pb.close();
    pb.finish().expect("dart path")
}

fn paint(c: Rgb, blend: BlendMode) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(Color::from_rgba8(c.0, c.1, c.2, 255));
    p.anti_alias = true;
    p.blend_mode = blend;
    p
}

/// Draws the mark into `pm`, scaled so the 100-unit grid spans `size` pixels at `(x, y)`.
/// The gap around the wingman is knocked out to transparent.
pub fn draw_mark(pm: &mut Pixmap, x: f32, y: f32, size: f32, lead: Rgb, wing: Rgb) {
    let pad = (size * 0.08).max(2.0).ceil();
    let scratch_w = (size + pad * 2.0).ceil().max(4.0) as u32;
    let ox = x.floor() - pad;
    let oy = y.floor() - pad;
    let local_t = Transform::from_scale(size / 100.0, size / 100.0).post_translate(x - ox, y - oy);
    let t = Transform::from_scale(size / 100.0, size / 100.0).post_translate(x, y);
    let lead_path = dart(&LEAD);
    let wing_path = dart(&WING);
    let join = |width| Stroke {
        width,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    // Lead dart, then the knockout gap (a 10-unit round stroke around the wingman), then the
    // wingman, as in the SVG mask. Render into a tight scratch pixmap instead of a full canvas.
    let mut lead_pm = Pixmap::new(scratch_w, scratch_w).expect("pixmap");
    lead_pm.fill_path(
        &lead_path,
        &paint(lead, BlendMode::SourceOver),
        FillRule::Winding,
        local_t,
        None,
    );
    lead_pm.stroke_path(
        &lead_path,
        &paint(lead, BlendMode::SourceOver),
        &join(2.0),
        local_t,
        None,
    );
    lead_pm.fill_path(
        &wing_path,
        &paint(lead, BlendMode::Clear),
        FillRule::Winding,
        local_t,
        None,
    );
    lead_pm.stroke_path(
        &wing_path,
        &paint(lead, BlendMode::Clear),
        &join(10.0),
        local_t,
        None,
    );
    pm.draw_pixmap(
        ox as i32,
        oy as i32,
        lead_pm.as_ref(),
        &tiny_skia::PixmapPaint::default(),
        Transform::identity(),
        None,
    );
    pm.fill_path(
        &wing_path,
        &paint(wing, BlendMode::SourceOver),
        FillRule::Winding,
        t,
        None,
    );
    pm.stroke_path(
        &wing_path,
        &paint(wing, BlendMode::SourceOver),
        &join(2.0),
        t,
        None,
    );
}

/// The mark alone on a transparent square (Night colours: white lead, volt wingman).
pub fn mark(size: u32) -> Pixmap {
    let mut pm = Pixmap::new(size, size).expect("pixmap");
    draw_mark(&mut pm, 0.0, 0.0, size as f32, night::INK, night::VOLT);
    pm
}

/// The app icon: the mark on a black rounded tile (radius 58/256 of the side).
pub fn app_icon(size: u32) -> Pixmap {
    let mut pm = Pixmap::new(size, size).expect("pixmap");
    let s = size as f32;
    let r = s * 58.0 / 256.0;
    let k = 0.552_284_8 * r;
    let mut pb = PathBuilder::new();
    pb.move_to(r, 0.0);
    pb.line_to(s - r, 0.0);
    pb.cubic_to(s - r + k, 0.0, s, r - k, s, r);
    pb.line_to(s, s - r);
    pb.cubic_to(s, s - r + k, s - r + k, s, s - r, s);
    pb.line_to(r, s);
    pb.cubic_to(r - k, s, 0.0, s - r + k, 0.0, s - r);
    pb.line_to(0.0, r);
    pb.cubic_to(0.0, r - k, r - k, 0.0, r, 0.0);
    pb.close();
    if let Some(tile) = pb.finish() {
        pm.fill_path(
            &tile,
            &paint(night::SURFACE_100, BlendMode::SourceOver),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
    // The SVG gives the mark 160 of 256 units. In a title bar or a tray that is ten pixels
    // or so, too few for two darts, so small icons fill more of the tile.
    let side = s * match size {
        0..=24 => 0.84,
        25..=40 => 0.75,
        _ => 160.0 / 256.0,
    };
    let edge = (s - side) / 2.0;
    draw_mark(&mut pm, edge, edge, side, night::INK, night::VOLT);
    pm
}

/// Straight (not premultiplied) RGBA bytes, as window icons and textures expect.
pub fn to_rgba(pm: &Pixmap) -> Vec<u8> {
    let mut out = Vec::with_capacity(pm.data().len());
    for p in pm.pixels() {
        let c = p.demultiply();
        out.extend([c.red(), c.green(), c.blue(), c.alpha()]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mark_has_both_darts_and_a_gap() {
        let pm = mark(100);
        let at = |x: u32, y: u32| pm.pixel(x, y).unwrap().demultiply();
        let lead = at(20, 20);
        assert_eq!(
            (lead.red(), lead.green(), lead.blue()),
            (night::INK.0, night::INK.1, night::INK.2)
        );
        let wing = at(65, 65);
        assert_eq!(
            (wing.red(), wing.green(), wing.blue()),
            (night::VOLT.0, night::VOLT.1, night::VOLT.2)
        );
        // Just outside the wingman's tip: knocked out.
        assert_eq!(at(32, 32).alpha(), 0);
    }

    #[test]
    fn icon_is_an_opaque_tile() {
        let pm = app_icon(64);
        assert_eq!(pm.pixel(32, 4).unwrap().alpha(), 255);
        assert_eq!(pm.pixel(0, 0).unwrap().alpha(), 0, "rounded corner");
    }
}
