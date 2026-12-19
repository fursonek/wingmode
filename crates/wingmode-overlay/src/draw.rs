//! Draws the overlay for one monitor into a premultiplied RGBA pixmap. Portable and pure, so
//! it is tested without a window.

use ab_glyph::{Font, FontRef, PxScale, ScaleFont, point};
use tiny_skia::{
    Color, FillRule, LineCap, Paint, PathBuilder, Pixmap, Stroke, StrokeDash, Transform,
};
use wingmode_theme::{Rgb, calls, fonts, night};

/// What the overlay shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OverlayState {
    Hidden,
    /// Wingmode has control: brackets, the volt badge and the current waypoint.
    Agent {
        waypoint: Option<String>,
    },
    /// Waiting for the person's decision.
    Hold {
        question: String,
    },
    /// The person has the controls; shown briefly, then hidden.
    You,
}

fn color(c: Rgb, alpha: f32) -> Color {
    Color::from_rgba8(c.0, c.1, c.2, (alpha.clamp(0.0, 1.0) * 255.0).round() as u8)
}

fn paint(c: Rgb, alpha: f32) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(color(c, alpha));
    p.anti_alias = true;
    p
}

fn rounded(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    let r = r.min(w / 2.0).min(h / 2.0);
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

/// Text set in one font at one size, with letter spacing.
struct Text<'f> {
    font: FontRef<'f>,
    px: f32,
    tracking: f32,
}

impl<'f> Text<'f> {
    fn new(bytes: &'f [u8], px: f32, tracking_em: f32) -> Self {
        let font = FontRef::try_from_slice(bytes).expect("bundled font parses");
        Self {
            font,
            px,
            tracking: tracking_em * px,
        }
    }

    fn width(&self, s: &str) -> f32 {
        let f = self.font.as_scaled(PxScale::from(self.px));
        let mut w = 0.0;
        let mut prev = None;
        for c in s.chars() {
            let id = f.glyph_id(c);
            if let Some(p) = prev {
                w += f.kern(p, id);
            }
            w += f.h_advance(id) + self.tracking;
            prev = Some(id);
        }
        (w - self.tracking).max(0.0)
    }

    /// Height from the top of capitals to the baseline.
    fn cap_height(&self) -> f32 {
        let f = self.font.as_scaled(PxScale::from(self.px));
        let id = f.glyph_id('H');
        f.outline_glyph(id.with_scale(PxScale::from(self.px)))
            .map(|g| g.px_bounds().height())
            .unwrap_or(self.px * 0.7)
    }

    /// Draws `s` with its baseline at `y`, starting at `x`.
    fn draw(&self, pm: &mut Pixmap, s: &str, x: f32, y: f32, c: Rgb, alpha: f32) {
        let scaled = self.font.as_scaled(PxScale::from(self.px));
        let (w, h) = (pm.width() as i32, pm.height() as i32);
        let data = pm.data_mut();
        let mut pen = x;
        let mut prev = None;
        for ch in s.chars() {
            let id = scaled.glyph_id(ch);
            if let Some(p) = prev {
                pen += scaled.kern(p, id);
            }
            let glyph = id.with_scale_and_position(PxScale::from(self.px), point(pen, y));
            if let Some(outline) = self.font.outline_glyph(glyph) {
                let b = outline.px_bounds();
                outline.draw(|gx, gy, cov| {
                    let px = b.min.x as i32 + gx as i32;
                    let py = b.min.y as i32 + gy as i32;
                    if px < 0 || py < 0 || px >= w || py >= h {
                        return;
                    }
                    let a = (cov * alpha).clamp(0.0, 1.0);
                    let i = (py as usize * w as usize + px as usize) * 4;
                    let src = [c.0, c.1, c.2];
                    for k in 0..3 {
                        let d = data[i + k] as f32;
                        data[i + k] = (src[k] as f32 * a + d * (1.0 - a)).round() as u8;
                    }
                    let da = data[i + 3] as f32;
                    data[i + 3] = (255.0 * a + da * (1.0 - a)).round() as u8;
                });
            }
            pen += scaled.h_advance(id) + self.tracking;
            prev = Some(id);
        }
    }
}

fn ellipsize(s: &str, max_chars: usize) -> String {
    let s = s.trim();
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// The four volt corner brackets, with a dark outline so they read on light screens too.
fn brackets(pm: &mut Pixmap, s: f32) {
    let (w, h) = (pm.width() as f32, pm.height() as f32);
    let inset = 10.0 * s;
    let arm = 40.0 * s;
    let corners = [
        (inset, inset, 1.0, 1.0),
        (w - inset, inset, -1.0, 1.0),
        (inset, h - inset, 1.0, -1.0),
        (w - inset, h - inset, -1.0, -1.0),
    ];
    for (outline, c, width) in [
        (true, night::SURFACE_100, 7.0 * s),
        (false, night::VOLT, 4.0 * s),
    ] {
        let p = paint(c, if outline { 0.7 } else { 1.0 });
        let stroke = Stroke {
            width,
            line_cap: LineCap::Square,
            ..Stroke::default()
        };
        for (x, y, dx, dy) in corners {
            let mut pb = PathBuilder::new();
            pb.move_to(x + arm * dx, y);
            pb.line_to(x, y);
            pb.line_to(x, y + arm * dy);
            if let Some(path) = pb.finish() {
                pm.stroke_path(&path, &p, &stroke, Transform::identity(), None);
            }
        }
    }
}

/// Badge kinds, after `wm-control`.
#[derive(Clone, Copy)]
enum Badge {
    Agent,
    Hold,
    You,
}

/// Draws the control badge centred at `cx`, top at `y`. Returns its bottom edge.
fn badge(pm: &mut Pixmap, kind: Badge, cx: f32, y: f32, s: f32, dot_on: bool) -> f32 {
    let text = Text::new(fonts::MONO_SEMIBOLD, 12.0 * s, 0.12);
    let words = match kind {
        Badge::Agent => calls::AGENT,
        Badge::Hold => calls::HOLD,
        Badge::You => calls::YOU,
    }
    .to_uppercase();
    let (pad, dot, gap, height) = (12.0 * s, 7.0 * s, 8.0 * s, 30.0 * s);
    let width = pad + dot + gap + text.width(&words) + pad;
    let x = (cx - width / 2.0).round();
    let Some(pill) = rounded(x, y, width, height, height / 2.0) else {
        return y + height;
    };
    let (fill, ink) = match kind {
        Badge::Agent => (night::VOLT, night::ON_SIGNAL),
        Badge::You => (night::ICE, night::ON_ICE),
        Badge::Hold => (night::SURFACE_200, night::INK),
    };
    if matches!(kind, Badge::Agent) {
        // The night glow: a few soft volt rings behind the pill.
        for i in 1..=4 {
            let g = i as f32 * 3.0 * s;
            if let Some(ring) = rounded(
                x - g,
                y - g,
                width + 2.0 * g,
                height + 2.0 * g,
                height / 2.0 + g,
            ) {
                pm.fill_path(
                    &ring,
                    &paint(night::VOLT, 0.07),
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
        }
    }
    pm.fill_path(
        &pill,
        &paint(
            fill,
            if matches!(kind, Badge::Hold) {
                0.94
            } else {
                1.0
            },
        ),
        FillRule::Winding,
        Transform::identity(),
        None,
    );
    if matches!(kind, Badge::Hold) {
        let stroke = Stroke {
            width: 1.0 * s,
            dash: StrokeDash::new(vec![4.0 * s, 3.0 * s], 0.0),
            ..Stroke::default()
        };
        pm.stroke_path(
            &pill,
            &paint(night::LINE_STRONG, 1.0),
            &stroke,
            Transform::identity(),
            None,
        );
    }
    let dot_x = x + pad;
    let dot_y = y + (height - dot) / 2.0;
    if let Some(d) = rounded(dot_x, dot_y, dot, dot, dot / 2.0) {
        if matches!(kind, Badge::Hold) {
            let stroke = Stroke {
                width: 1.5 * s,
                ..Stroke::default()
            };
            pm.stroke_path(&d, &paint(ink, 1.0), &stroke, Transform::identity(), None);
        } else {
            let a = if dot_on { 1.0 } else { 0.2 };
            pm.fill_path(
                &d,
                &paint(ink, a),
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
    }
    let baseline = y + (height + text.cap_height()) / 2.0;
    text.draw(pm, &words, dot_x + dot + gap, baseline.round(), ink, 1.0);
    y + height
}

/// A readout chip under the badge: "WP 02 · Opening Notepad" or a hold question.
fn chip(pm: &mut Pixmap, lead: Option<&str>, body: &str, cx: f32, y: f32, s: f32) {
    let text = Text::new(fonts::MONO_REGULAR, 13.0 * s, 0.0);
    let lead_text = Text::new(fonts::MONO_SEMIBOLD, 13.0 * s, 0.0);
    let body = ellipsize(body, 72);
    let sep = "  ";
    let lead_w = lead
        .map(|l| lead_text.width(l) + text.width(sep))
        .unwrap_or(0.0);
    let (pad_x, height) = (14.0 * s, 32.0 * s);
    let width = pad_x + lead_w + text.width(&body) + pad_x;
    let x = (cx - width / 2.0).round();
    if let Some(r) = rounded(x, y, width, height, 10.0 * s) {
        pm.fill_path(
            &r,
            &paint(night::SURFACE_200, 0.92),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
        let stroke = Stroke {
            width: 1.0 * s,
            ..Stroke::default()
        };
        pm.stroke_path(
            &r,
            &paint(night::LINE, 1.0),
            &stroke,
            Transform::identity(),
            None,
        );
    }
    let baseline = (y + (height + text.cap_height()) / 2.0).round();
    let mut pen = x + pad_x;
    if let Some(l) = lead {
        lead_text.draw(pm, l, pen, baseline, night::VOLT, 1.0);
        pen += lead_w;
    }
    text.draw(pm, &body, pen, baseline, night::INK, 1.0);
}

/// Renders `state` for a monitor of `w`×`h` physical pixels at DPI `scale`.
/// Returns `None` for [`OverlayState::Hidden`].
pub fn render(state: &OverlayState, w: u32, h: u32, scale: f32, dot_on: bool) -> Option<Pixmap> {
    if matches!(state, OverlayState::Hidden) {
        return None;
    }
    let mut pm = Pixmap::new(w.max(1), h.max(1))?;
    let s = scale.max(0.5);
    let cx = w as f32 / 2.0;
    let top = 18.0 * s;
    match state {
        OverlayState::Hidden => {}
        OverlayState::Agent { waypoint } => {
            brackets(&mut pm, s);
            let bottom = badge(&mut pm, Badge::Agent, cx, top, s, dot_on);
            if let Some(wp) = waypoint {
                let (lead, body) = match wp.split_once(" · ") {
                    Some((l, b)) if l.starts_with("WP ") => (Some(l), b),
                    _ => (None, wp.as_str()),
                };
                chip(&mut pm, lead, body, cx, bottom + 10.0 * s, s);
            }
        }
        OverlayState::Hold { question } => {
            let bottom = badge(&mut pm, Badge::Hold, cx, top, s, true);
            chip(&mut pm, None, question, cx, bottom + 10.0 * s, s);
        }
        OverlayState::You => {
            badge(&mut pm, Badge::You, cx, top, s, true);
        }
    }
    Some(pm)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn px(pm: &Pixmap, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * pm.width() + x) * 4) as usize;
        pm.data()[i..i + 4].try_into().unwrap()
    }

    #[test]
    fn hidden_draws_nothing() {
        assert!(render(&OverlayState::Hidden, 800, 600, 1.0, true).is_none());
    }

    #[test]
    fn agent_has_volt_brackets_and_clear_middle() {
        let pm = render(
            &OverlayState::Agent {
                waypoint: Some("WP 01 · Opening Notepad".into()),
            },
            800,
            600,
            1.0,
            true,
        )
        .unwrap();
        // Top-left bracket arm: volt.
        assert_eq!(px(&pm, 30, 10), [0xc8, 0xff, 0x3d, 0xff]);
        // The middle of the screen stays fully transparent: the desktop shows through.
        assert_eq!(px(&pm, 400, 400)[3], 0);
        // The badge is drawn at the top centre.
        assert!(px(&pm, 400, 33)[3] > 200);
    }

    #[test]
    fn you_has_no_brackets() {
        let pm = render(&OverlayState::You, 800, 600, 1.0, true).unwrap();
        assert_eq!(px(&pm, 30, 10)[3], 0);
    }

    #[test]
    #[ignore = "writes target/overlay-*.png for a visual check"]
    fn write_samples() {
        let states = [
            (
                "agent",
                OverlayState::Agent {
                    waypoint: Some("WP 02 · Typing hello into Notepad".into()),
                },
            ),
            (
                "hold",
                OverlayState::Hold {
                    question: "Send this email to 3 people?".into(),
                },
            ),
            ("you", OverlayState::You),
        ];
        for (name, st) in states {
            let mut pm = render(&st, 1280, 720, 1.25, true).unwrap();
            // Composite over a mid-grey desktop so the PNG shows what a person sees.
            let mut bg = Pixmap::new(1280, 720).unwrap();
            bg.fill(Color::from_rgba8(60, 66, 76, 255));
            bg.draw_pixmap(
                0,
                0,
                pm.as_ref(),
                &tiny_skia::PixmapPaint::default(),
                Transform::identity(),
                None,
            );
            pm = bg;
            let path = format!(
                "{}/../../target/overlay-{name}.png",
                env!("CARGO_MANIFEST_DIR")
            );
            std::fs::write(&path, encode_png(&pm)).unwrap();
        }
    }

    fn encode_png(pm: &Pixmap) -> Vec<u8> {
        let mut rgba = Vec::with_capacity(pm.data().len());
        for p in pm.pixels() {
            let c = p.demultiply();
            rgba.extend([c.red(), c.green(), c.blue(), c.alpha()]);
        }
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, pm.width(), pm.height());
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header().unwrap().write_image_data(&rgba).unwrap();
        }
        out
    }
}
