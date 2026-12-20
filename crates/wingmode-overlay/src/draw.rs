//! Draws the overlay for one monitor into a premultiplied RGBA pixmap. Portable and pure, so
//! it is tested without a window.

use ab_glyph::{Font, FontRef, PxScale, ScaleFont, point};
use tiny_skia::{
    Color, FillRule, GradientStop, LineCap, LinearGradient, Paint, PathBuilder, Pixmap, Point,
    RadialGradient, SpreadMode, Stroke, Transform,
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

/// The four architectural corner brackets: slender volt hairlines with a subtle dark halo so
/// they stay legible on bright wallpapers without feeling heavy.
fn brackets(pm: &mut Pixmap, s: f32) {
    let (w, h) = (pm.width() as f32, pm.height() as f32);
    let inset = 10.0 * s;
    let arm = 26.0 * s;
    let corners = [
        (inset, inset, 1.0, 1.0),
        (w - inset, inset, -1.0, 1.0),
        (inset, h - inset, 1.0, -1.0),
        (w - inset, h - inset, -1.0, -1.0),
    ];
    for (outline, c, width, a) in [
        (true, night::SURFACE_100, 4.2 * s, 0.38),
        (false, night::VOLT, 2.0 * s, 0.94),
    ] {
        let p = paint(c, a);
        let stroke = Stroke {
            width,
            line_cap: if outline {
                LineCap::Round
            } else {
                LineCap::Square
            },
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

/// Draws a circle centered at `(cx, cy)` with radius `r`.
fn circle(pm: &mut Pixmap, cx: f32, cy: f32, r: f32, c: Rgb, alpha: f32) {
    if let Some(path) = rounded(cx - r, cy - r, r * 2.0, r * 2.0, r) {
        pm.fill_path(
            &path,
            &paint(c, alpha),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

/// Smooth soft radial glow with zero concentric banding rings.
fn radial_glow(pm: &mut Pixmap, cx: f32, cy: f32, r: f32, c: Rgb, peak_alpha: f32) {
    let stops = vec![
        GradientStop::new(0.0, color(c, peak_alpha)),
        GradientStop::new(0.32, color(c, peak_alpha * 0.56)),
        GradientStop::new(0.62, color(c, peak_alpha * 0.18)),
        GradientStop::new(0.85, color(c, peak_alpha * 0.04)),
        GradientStop::new(1.0, color(c, 0.0)),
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
    if let Some(path) = rounded(cx - r, cy - r, r * 2.0, r * 2.0, r) {
        pm.fill_path(&path, &p, FillRule::Winding, Transform::identity(), None);
    }
}

/// Builds a smooth organic multi-lobed rosette path (high-resolution Catmull-free curve).
fn rosette_path(cx: f32, cy: f32, base_r: f32, phase: f32) -> Option<tiny_skia::Path> {
    const STEPS: usize = 128;
    let mut pb = PathBuilder::new();
    for i in 0..STEPS {
        let t = i as f32 / STEPS as f32 * std::f32::consts::TAU;
        let lobe = 0.085 * (7.0 * t + phase).cos() + 0.025 * (3.0 * t - phase * 0.6).sin();
        let r = base_r * (1.0 + lobe);
        let x = cx + t.cos() * r;
        let y = cy + t.sin() * r;
        if i == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    pb.close();
    pb.finish()
}

/// Palette for the sculpted rosette emblem.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrbKind {
    /// Quiet standby state in the command bar.
    Idle,
    /// Wingmode is flying.
    Agent,
    /// Waiting for the person's approval.
    Hold,
    /// Microphone is open / transcribing.
    Listening,
    /// Flight completed cleanly.
    Done,
    /// Person has control.
    You,
}

/// Renders just the sculpted glowing rosette centered in a `px × px` transparent pixmap
/// (with enough padding for the full radial bloom).
pub fn render_orb(kind: OrbKind, px: u32, pulse_on: bool) -> Option<Pixmap> {
    render_orb_phase(kind, px, pulse_on, if pulse_on { 0.15 } else { 0.6 })
}

/// Renders the sculpted glowing rosette at an explicit petal rotation `phase` (radians).
pub fn render_orb_phase(kind: OrbKind, px: u32, pulse_on: bool, phase: f32) -> Option<Pixmap> {
    let mut pm = Pixmap::new(px.max(1), px.max(1))?;
    // Base `emblem_orb` outer_r is 18*s and bloom reaches 18*2.55 ≈ 46*s -> fit inside 52*s half-width.
    let s = px as f32 / 104.0;
    let c = px as f32 / 2.0;
    let badge = match kind {
        OrbKind::Idle => Badge::Idle,
        OrbKind::Agent => Badge::Agent,
        OrbKind::Hold | OrbKind::Listening => Badge::Hold,
        OrbKind::Done => Badge::Done,
        OrbKind::You => Badge::You,
    };
    emblem_orb_phase(&mut pm, badge, c, c, s, pulse_on, phase);
    Some(pm)
}

/// Draws a sculpted luminous organic rosette emblem with Wingmode's two-dart mark inside.
/// Designed to sit cleanly in front of (and just kissing) the top edge of the capsule.
fn emblem_orb(pm: &mut Pixmap, kind: Badge, cx: f32, cy: f32, s: f32, pulse_on: bool) {
    let phase = if pulse_on { 0.15 } else { 0.6 };
    emblem_orb_phase(pm, kind, cx, cy, s, pulse_on, phase);
}

fn emblem_orb_phase(
    pm: &mut Pixmap,
    kind: Badge,
    cx: f32,
    cy: f32,
    s: f32,
    pulse_on: bool,
    phase: f32,
) {
    let outer_r = 18.0 * s;
    let core_r = 13.0 * s;
    let intensity = if matches!(kind, Badge::Idle) {
        if pulse_on { 0.85 } else { 0.52 }
    } else if pulse_on {
        1.0
    } else {
        0.72
    };

    let (aura, hi, mid, deep, core_fill, lead, wing) = match kind {
        Badge::Idle => (
            Rgb(148, 163, 184),
            Rgb(226, 232, 240),
            Rgb(100, 116, 139),
            Rgb(30, 41, 59),
            Some(Rgb(9, 13, 20)),
            night::INK,
            Rgb(200, 255, 61),
        ),
        Badge::Agent => (
            Rgb(163, 230, 53),
            Rgb(236, 252, 203),
            Rgb(163, 230, 53),
            Rgb(63, 98, 18),
            Some(Rgb(9, 13, 20)),
            night::INK,
            Rgb(200, 255, 61),
        ),
        Badge::Hold => (
            Rgb(96, 165, 250),
            Rgb(224, 242, 254),
            Rgb(96, 165, 250),
            Rgb(29, 78, 216),
            Some(Rgb(9, 13, 20)),
            night::INK,
            Rgb(125, 211, 252),
        ),
        Badge::Done => (
            Rgb(52, 211, 153),
            Rgb(209, 250, 229),
            Rgb(52, 211, 153),
            Rgb(4, 120, 87),
            Some(Rgb(9, 13, 20)),
            night::INK,
            Rgb(52, 211, 153),
        ),
        Badge::You => (
            night::ICE,
            Rgb(232, 246, 255),
            Rgb(142, 206, 255),
            Rgb(58, 124, 204),
            None,
            night::SURFACE_100,
            night::SURFACE_200,
        ),
    };

    // Smooth atmospheric bloom behind the rosette (no stepped rings).
    radial_glow(pm, cx, cy, outer_r * 2.55, aura, 0.34 * intensity);
    // Resting idle orb emits a soft expanding ice whisper halo (Aero Liquid signature).
    if matches!(kind, Badge::Idle) {
        let t = (phase / std::f32::consts::TAU).rem_euclid(1.0);
        let halo_r = outer_r * (1.02 + t * 1.18);
        let halo_a = (1.0 - t).powi(2) * 0.38;
        if halo_a > 0.01
            && let Some(ring) =
                rounded(cx - halo_r, cy - halo_r, halo_r * 2.0, halo_r * 2.0, halo_r)
        {
            let stroke = Stroke {
                width: 1.0 * s,
                ..Stroke::default()
            };
            pm.stroke_path(
                &ring,
                &paint(Rgb(186, 230, 253), halo_a),
                &stroke,
                Transform::identity(),
                None,
            );
        }
    }
    // Subtle soft contact shadow grounding the emblem over the capsule edge.
    radial_glow(
        pm,
        cx,
        cy + 4.5 * s,
        outer_r * 1.15,
        night::SURFACE_100,
        0.38,
    );

    // Sculpted 7-lobe organic rosette shaded diagonally like liquid glass.
    if let Some(rosette) = rosette_path(cx, cy, outer_r, phase) {
        let stops = vec![
            GradientStop::new(0.0, color(hi, 0.98 * intensity + 0.02)),
            GradientStop::new(0.48, color(mid, 0.96)),
            GradientStop::new(1.0, color(deep, 0.98)),
        ];
        if let Some(shader) = LinearGradient::new(
            Point::from_xy(cx - outer_r, cy - outer_r),
            Point::from_xy(cx + outer_r, cy + outer_r),
            stops,
            SpreadMode::Pad,
            Transform::identity(),
        ) {
            let p = Paint {
                shader,
                anti_alias: true,
                ..Paint::default()
            };
            pm.fill_path(&rosette, &p, FillRule::Winding, Transform::identity(), None);
        }

        // Top-left luminous specular sheen inside the rosette.
        let spec_stops = vec![
            GradientStop::new(0.0, color(night::INK, 0.42)),
            GradientStop::new(0.55, color(night::INK, 0.08)),
            GradientStop::new(1.0, color(night::INK, 0.0)),
        ];
        if let Some(spec) = RadialGradient::new(
            Point::from_xy(cx - outer_r * 0.32, cy - outer_r * 0.38),
            0.0,
            Point::from_xy(cx - outer_r * 0.32, cy - outer_r * 0.38),
            outer_r * 0.95,
            spec_stops,
            SpreadMode::Pad,
            Transform::identity(),
        ) {
            let p = Paint {
                shader: spec,
                anti_alias: true,
                ..Paint::default()
            };
            pm.fill_path(&rosette, &p, FillRule::Winding, Transform::identity(), None);
        }

        // Whisper-thin luminous edge highlight.
        let rim = Stroke {
            width: 0.75 * s,
            ..Stroke::default()
        };
        pm.stroke_path(
            &rosette,
            &paint(night::INK, 0.24),
            &rim,
            Transform::identity(),
            None,
        );
    }

    // Obsidian glass inner core for Agent/Hold so the white+accent two-dart mark pops crisply.
    if let Some(core) = core_fill
        && let Some(path) = rounded(cx - core_r, cy - core_r, core_r * 2.0, core_r * 2.0, core_r)
    {
        let core_stops = vec![
            GradientStop::new(0.0, color(night::SURFACE_300, 0.98)),
            GradientStop::new(0.55, color(core, 0.98)),
            GradientStop::new(1.0, color(Rgb(3, 4, 7), 1.0)),
        ];
        if let Some(shader) = LinearGradient::new(
            Point::from_xy(cx - core_r, cy - core_r),
            Point::from_xy(cx + core_r, cy + core_r),
            core_stops,
            SpreadMode::Pad,
            Transform::identity(),
        ) {
            let p = Paint {
                shader,
                anti_alias: true,
                ..Paint::default()
            };
            pm.fill_path(&path, &p, FillRule::Winding, Transform::identity(), None);
        }
        let inner_rim = Stroke {
            width: 0.8 * s,
            ..Stroke::default()
        };
        pm.stroke_path(
            &path,
            &paint(night::INK, 0.14),
            &inner_rim,
            Transform::identity(),
            None,
        );
    }

    // Crisp two-dart Wingmode mark centered inside the emblem.
    let mark_size = if core_fill.is_some() {
        15.0 * s
    } else {
        17.0 * s
    };
    crate::mark::draw_mark(
        pm,
        cx - mark_size / 2.0,
        cy - mark_size / 2.0,
        mark_size,
        lead,
        wing,
    );
}

/// Badge kinds, after `wm-control`.
#[derive(Clone, Copy)]
enum Badge {
    Idle,
    Agent,
    Hold,
    Done,
    You,
}

struct Capsule<'a> {
    kind: Badge,
    label: &'a str,
    detail: Option<&'a str>,
    cx: f32,
    y: f32,
    scale: f32,
    dot_on: bool,
}

/// Draws a single frosted obsidian capsule pill centered at `cx`, top at `y`.
fn capsule(pm: &mut Pixmap, spec: Capsule<'_>) -> f32 {
    let Capsule {
        kind,
        label,
        detail,
        cx,
        y,
        scale: s,
        dot_on,
    } = spec;
    let label_text = Text::new(fonts::SANS_SEMIBOLD, 12.5 * s, 0.0);
    let detail_text = Text::new(fonts::SANS_REGULAR, 12.0 * s, 0.0);
    let detail_clean = detail
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .map(|d| ellipsize(d, 40));

    let height = 28.0 * s;
    let pad_l = 12.0 * s;
    let pad_r = if matches!(kind, Badge::You) {
        12.0 * s
    } else {
        6.0 * s
    };
    let dot = 6.0 * s;
    let gap = 7.0 * s;
    let sep_gap = if detail_clean.is_some() {
        14.0 * s
    } else {
        0.0
    };
    let detail_w = detail_clean
        .as_deref()
        .map(|d| detail_text.width(d))
        .unwrap_or(0.0);
    let stop_zone = if matches!(kind, Badge::You) {
        0.0
    } else {
        24.0 * s
    };

    let width =
        pad_l + dot + gap + label_text.width(label) + sep_gap + detail_w + stop_zone + pad_r;
    let x = (cx - width / 2.0).round();

    let accent = match kind {
        Badge::Agent => night::VOLT,
        Badge::Done => Rgb(52, 211, 153),
        Badge::Idle | Badge::Hold | Badge::You => night::ICE,
    };

    // Soft feathered drop shadow (multi-step ultra-low alpha so no hard halo edge).
    for i in (1..=6).rev() {
        let t = i as f32 / 6.0;
        let expand = t * 7.5 * s;
        let dy = (1.5 + t * 3.5) * s;
        let a = 0.055 * (1.0 - t * 0.45);
        if let Some(sh) = rounded(
            x - expand,
            y + dy - expand * 0.55,
            width + expand * 2.0,
            height + expand * 1.15,
            (height + expand * 1.15) / 2.0,
        ) {
            pm.fill_path(
                &sh,
                &paint(night::SURFACE_100, a),
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
    }

    // Frosted dark obsidian capsule surface + crisp hairline rim.
    if let Some(pill) = rounded(x, y, width, height, height / 2.0) {
        pm.fill_path(
            &pill,
            &paint(night::SURFACE_200, 0.90),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
        let rim = Stroke {
            width: 1.0 * s,
            ..Stroke::default()
        };
        pm.stroke_path(
            &pill,
            &paint(
                match kind {
                    Badge::Agent => night::VOLT,
                    Badge::Hold => night::ICE,
                    Badge::Done => Rgb(52, 211, 153),
                    Badge::Idle | Badge::You => night::LINE_STRONG,
                },
                if matches!(kind, Badge::Idle | Badge::You) {
                    0.85
                } else {
                    0.36
                },
            ),
            &rim,
            Transform::identity(),
            None,
        );
    }

    // Status dot.
    let dot_x = x + pad_l;
    let dot_cy = y + height / 2.0;
    if matches!(kind, Badge::Hold) {
        if let Some(d) = rounded(dot_x, dot_cy - dot / 2.0, dot, dot, dot / 2.0) {
            let st = Stroke {
                width: 1.4 * s,
                ..Stroke::default()
            };
            pm.stroke_path(&d, &paint(accent, 0.95), &st, Transform::identity(), None);
        }
    } else {
        let a = if dot_on || matches!(kind, Badge::You) {
            1.0
        } else {
            0.35
        };
        circle(pm, dot_x + dot / 2.0, dot_cy, dot / 2.0, accent, a);
    }

    let mut pen = dot_x + dot + gap;
    let base_label = (y + (height + label_text.cap_height()) / 2.0).round();
    label_text.draw(pm, label, pen, base_label, night::INK, 1.0);
    pen += label_text.width(label);

    if let Some(d) = &detail_clean {
        let mid_x = pen + sep_gap * 0.5;
        circle(pm, mid_x, dot_cy, 1.2 * s, night::INK_MUTED, 0.7);
        pen += sep_gap;
        let base_detail = (y + (height + detail_text.cap_height()) / 2.0).round();
        detail_text.draw(pm, d, pen, base_detail, night::INK_MUTED, 1.0);
    }

    // Iconic circular stop indicator (mirrors the clean pill silhouette).
    if !matches!(kind, Badge::You) {
        let btn_r = 9.0 * s;
        let btn_cx = x + width - pad_r - btn_r;
        circle(pm, btn_cx, dot_cy, btn_r, night::INK, 0.92);
        let sq = 6.2 * s;
        if let Some(stop_sq) = rounded(btn_cx - sq / 2.0, dot_cy - sq / 2.0, sq, sq, 1.4 * s) {
            pm.fill_path(
                &stop_sq,
                &paint(night::SURFACE_100, 1.0),
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
    }

    y + height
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
    let orb_cy = 67.0 * s;
    let capsule_y = 86.0 * s;
    match state {
        OverlayState::Hidden => {}
        OverlayState::Agent { waypoint } => {
            brackets(&mut pm, s);
            let detail = waypoint.as_deref().map(|wp| match wp.split_once(" · ") {
                Some((l, b)) if l.starts_with("WP ") => b,
                _ => wp,
            });
            capsule(
                &mut pm,
                Capsule {
                    kind: Badge::Agent,
                    label: "Flying",
                    detail,
                    cx,
                    y: capsule_y,
                    scale: s,
                    dot_on,
                },
            );
            emblem_orb(&mut pm, Badge::Agent, cx, orb_cy, s, dot_on);
        }
        OverlayState::Hold { question } => {
            capsule(
                &mut pm,
                Capsule {
                    kind: Badge::Hold,
                    label: "Holding",
                    detail: Some(question.as_str()),
                    cx,
                    y: capsule_y,
                    scale: s,
                    dot_on: true,
                },
            );
            emblem_orb(&mut pm, Badge::Hold, cx, orb_cy, s, dot_on);
        }
        OverlayState::You => {
            capsule(
                &mut pm,
                Capsule {
                    kind: Badge::You,
                    label: calls::YOU,
                    detail: None,
                    cx,
                    y: capsule_y,
                    scale: s,
                    dot_on: true,
                },
            );
            emblem_orb(&mut pm, Badge::You, cx, orb_cy, s, true);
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
        // Top-left bracket arm: volt tinted over dark halo.
        let b = px(&pm, 30, 10);
        assert!(b[1] > 200 && b[3] > 220, "expected volt bracket, got {b:?}");
        // The middle of the screen stays fully transparent: the desktop shows through.
        assert_eq!(px(&pm, 400, 400)[3], 0);
        // The emblem orb + pill are drawn at the top centre.
        assert!(px(&pm, 400, 67)[3] > 200);
        assert!(px(&pm, 400, 100)[3] > 200);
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
