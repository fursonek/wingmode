//! Pure `tiny-skia` + `ab_glyph` renderer for Wingmode's 1:1 Aero Liquid floating UI.
//!
//! Renders true per-pixel alpha stadium pills (`r = h/2`), detached `22px` rounded glass cards
//! with transparent desktop gaps, multi-layer soft drop shadows, inner specular rim highlights,
//! and the sculpted 7-lobe glass rosette directly into a premultiplied RGBA `Pixmap`.

use std::f32::consts::{FRAC_PI_2, TAU};
use std::sync::LazyLock;

use ab_glyph::{Font, FontRef, PxScale, ScaleFont, point};
use tiny_skia::{
    Color, FillRule, GradientStop, LineCap, LineJoin, LinearGradient, Paint, PathBuilder, Pixmap,
    Point, RadialGradient, SpreadMode, Stroke, Transform,
};
use wingmode_theme::{Rgb, fonts};

use crate::mark::draw_mark;

/// Logical padding around the rendered islands so bloom and drop shadows never clip.
pub const PAD_X: f32 = 34.0;
pub const PAD_TOP: f32 = 32.0;
pub const PAD_BOTTOM: f32 = 38.0;

/// Logical center of the sculpted rosette relative to the rendered canvas top-left.
pub const ORB_SIZE: f32 = 44.0;
pub const ORB_RADIUS: f32 = 22.0;
pub const ORB_OVERLAP: f32 = 6.0;

/// Maximum width of the Ask drawer pill and detached glass cards.
pub const CARD_WIDTH: f32 = 392.0;
pub const PILL_HEIGHT: f32 = 36.0;
pub const DRAWER_HEIGHT: f32 = 42.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AeroHit {
    Orb,
    Input,
    ModeToggle,
    Mic,
    History,
    Settings,
    Send,
    Stop,
    PillBody,
    TraceToggle,
    Copy,
    ActionPrimary,
    HoldApprove,
    HoldEdit,
    HoldCancel,
}

#[derive(Debug, Clone, Copy)]
pub struct HitTarget {
    pub id: AeroHit,
    /// Logical rect `(x, y, w, h)` relative to the rendered canvas top-left.
    pub rect: (f32, f32, f32, f32),
}

impl HitTarget {
    pub fn contains(&self, lx: f32, ly: f32) -> bool {
        let (x, y, w, h) = self.rect;
        lx >= x && lx <= x + w && ly >= y && ly <= y + h
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BeadKind {
    Done,
    Now,
    Next,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AeroBead {
    pub text: String,
    pub kind: BeadKind,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AeroHold {
    pub question: String,
    pub subtitle: String,
    pub detail: String,
    pub verb: String,
    pub danger: bool,
    pub settled: bool,
    pub countdown_label: String,
    pub countdown_frac: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AeroView {
    Idle {
        /// `0.0` = orb only, `1.0` = Ask Wingmode pill fully revealed.
        reveal: f32,
        task: String,
        live: bool,
        focused: bool,
        caret_on: bool,
    },
    Listening {
        transcribing: bool,
        /// Audio level `0.0..=1.0` modulating the 9-bar waveform.
        level: f32,
    },
    Flying {
        waypoint: String,
    },
    Expanded {
        title: String,
        meta: String,
        beads: Vec<AeroBead>,
        whisper: String,
        whisper_sub: Option<String>,
        telemetry: String,
        show_trace: bool,
        trace_lines: Vec<String>,
        copied: bool,
        primary_action: Option<String>,
        done_tone: bool,
        error_tone: bool,
        flying: bool,
    },
    Hold {
        hold: AeroHold,
    },
    Done {
        summary: String,
    },
}

#[derive(Debug, Clone)]
pub struct AeroSnapshot {
    pub view: AeroView,
    pub phase: f32,
    pub time_secs: f32,
    pub scale: f32,
    pub hovered: Option<AeroHit>,
    pub orb_hovered: bool,
}

pub struct AeroFrame {
    pub pixmap: Pixmap,
    /// Logical width and height of the full transparent canvas.
    pub width_l: f32,
    pub height_l: f32,
    /// Logical horizontal center of the rosette inside the canvas.
    pub anchor_x_l: f32,
    /// Logical center Y of the rosette inside the canvas.
    pub orb_cy_l: f32,
    pub hits: Vec<HitTarget>,
}

fn rgba(r: u8, g: u8, b: u8, a: f32) -> Color {
    Color::from_rgba8(r, g, b, (a.clamp(0.0, 1.0) * 255.0).round() as u8)
}

fn rgb(c: Rgb, a: f32) -> Color {
    rgba(c.0, c.1, c.2, a)
}

fn solid(c: Color) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(c);
    p.anti_alias = true;
    p
}

fn rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    if w <= 0.5 || h <= 0.5 {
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

fn radial_glow(pm: &mut Pixmap, cx: f32, cy: f32, r: f32, c: Rgb, peak_alpha: f32) {
    let stops = vec![
        GradientStop::new(0.0, rgb(c, peak_alpha)),
        GradientStop::new(0.32, rgb(c, peak_alpha * 0.56)),
        GradientStop::new(0.62, rgb(c, peak_alpha * 0.18)),
        GradientStop::new(0.85, rgb(c, peak_alpha * 0.04)),
        GradientStop::new(1.0, rgb(c, 0.0)),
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
    if let Some(path) = rounded_rect(cx - r, cy - r, r * 2.0, r * 2.0, r) {
        pm.fill_path(&path, &p, FillRule::Winding, Transform::identity(), None);
    }
}

/// Silky smooth Gaussian-like multi-pass drop shadow (zero visible banding even on white).
#[allow(clippy::too_many_arguments)]
fn drop_shadow(pm: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, r: f32, s: f32, strength: f32) {
    const STEPS: usize = 8;
    for i in (0..STEPS).rev() {
        let t = i as f32 / (STEPS - 1) as f32;
        let sp = (1.0 + t * 18.0) * s;
        let dy = (1.5 + t * 10.5) * s;
        let a = (1.0 - t).powi(2) * 0.072 * strength;
        if let Some(path) = rounded_rect(
            x - sp,
            y - sp * 0.35 + dy,
            w + sp * 2.0,
            h + sp * 1.35,
            r + sp * 0.78,
        ) {
            pm.fill_path(
                &path,
                &solid(rgba(2, 6, 12, a)),
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
    }
}

/// Draws an Aero Liquid smoked-glass surface with shadow, inner top sheen, crisp rim,
/// and delicate specular top highlight matching `wingmode-brand-prototypes.html`.
#[allow(clippy::too_many_arguments)]
fn draw_glass(
    pm: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    s: f32,
    fill_a: f32,
    rim_a: f32,
    shadow_strength: f32,
    alpha_mul: f32,
) {
    if alpha_mul <= 0.01 {
        return;
    }
    drop_shadow(pm, x, y, w, h, r, s, shadow_strength * alpha_mul);
    let Some(path) = rounded_rect(x, y, w, h, r) else {
        return;
    };
    // Smoked dark glass base (vertical depth gradient).
    let stops = vec![
        GradientStop::new(0.0, rgba(20, 26, 39, fill_a * alpha_mul)),
        GradientStop::new(0.55, rgba(13, 17, 27, (fill_a + 0.04) * alpha_mul)),
        GradientStop::new(1.0, rgba(10, 13, 21, (fill_a + 0.06) * alpha_mul)),
    ];
    if let Some(shader) = LinearGradient::new(
        Point::from_xy(x, y),
        Point::from_xy(x, y + h),
        stops,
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
    // Delicate inner top highlight line (`inset 0 1px 0 rgba(255,255,255,0.16)`).
    let pad_l = r.min(w * 0.4).max(8.0 * s);
    if w > pad_l * 2.0 + 4.0 * s {
        let mut pb = PathBuilder::new();
        pb.move_to(x + pad_l, y + 1.0 * s);
        pb.line_to(x + w - pad_l, y + 1.0 * s);
        if let Some(line) = pb.finish() {
            let h_stops = vec![
                GradientStop::new(0.0, rgba(255, 255, 255, 0.0)),
                GradientStop::new(0.22, rgba(255, 255, 255, 0.22 * alpha_mul)),
                GradientStop::new(0.78, rgba(255, 255, 255, 0.22 * alpha_mul)),
                GradientStop::new(1.0, rgba(255, 255, 255, 0.0)),
            ];
            if let Some(shader) = LinearGradient::new(
                Point::from_xy(x + pad_l, y),
                Point::from_xy(x + w - pad_l, y),
                h_stops,
                SpreadMode::Pad,
                Transform::identity(),
            ) {
                let p = Paint {
                    shader,
                    anti_alias: true,
                    ..Paint::default()
                };
                let st = Stroke {
                    width: 1.0 * s,
                    ..Stroke::default()
                };
                pm.stroke_path(&line, &p, &st, Transform::identity(), None);
            }
        }
    }
    // Crisp 1px translucent glass rim.
    let rim = Stroke {
        width: 1.0 * s,
        ..Stroke::default()
    };
    pm.stroke_path(
        &path,
        &solid(rgba(255, 255, 255, rim_a * alpha_mul)),
        &rim,
        Transform::identity(),
        None,
    );
}

#[derive(Clone, Copy)]
enum Tone {
    Idle,
    Ice,
    Fly,
    Done,
}

fn rosette_path(cx: f32, cy: f32, base_r: f32, phase: f32) -> Option<tiny_skia::Path> {
    const STEPS: usize = 128;
    let mut pb = PathBuilder::new();
    for i in 0..STEPS {
        let t = i as f32 / STEPS as f32 * TAU;
        let lobe = 0.092 * (7.0 * t + phase).cos() + 0.025 * (3.0 * t - phase * 0.6).sin();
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

#[allow(clippy::too_many_arguments)]
fn draw_rosette(
    pm: &mut Pixmap,
    tone: Tone,
    cx: f32,
    cy: f32,
    s: f32,
    phase: f32,
    hovered: bool,
    with_contact: bool,
) {
    let hover_scale = if hovered { 1.06 } else { 1.0 };
    let breathe = 1.0 + 0.026 * (phase * 1.0).sin();
    let outer_r = 18.8 * s * hover_scale * breathe;
    let core_r = 12.8 * s * hover_scale;
    let (aura, hi, mid, deep, wing) = match tone {
        Tone::Idle => (
            if hovered {
                Rgb(125, 211, 252)
            } else {
                Rgb(148, 163, 184)
            },
            Rgb(226, 232, 240),
            Rgb(100, 116, 139),
            Rgb(30, 41, 59),
            Rgb(200, 255, 61),
        ),
        Tone::Ice => (
            Rgb(96, 165, 250),
            Rgb(224, 242, 254),
            Rgb(96, 165, 250),
            Rgb(29, 78, 216),
            Rgb(125, 211, 252),
        ),
        Tone::Fly => (
            Rgb(163, 230, 53),
            Rgb(236, 252, 203),
            Rgb(163, 230, 53),
            Rgb(63, 98, 18),
            Rgb(200, 255, 61),
        ),
        Tone::Done => (
            Rgb(52, 211, 153),
            Rgb(209, 250, 229),
            Rgb(52, 211, 153),
            Rgb(4, 120, 87),
            Rgb(52, 211, 153),
        ),
    };

    let glow_a = match tone {
        Tone::Idle if hovered => 0.44,
        Tone::Idle => 0.28,
        _ => 0.42,
    };
    radial_glow(pm, cx, cy, outer_r * 2.45, aura, glow_a);

    // Resting idle whisper halo ring (`animation: radar 3.2s ease-out infinite`).
    if matches!(tone, Tone::Idle) {
        let t = (phase / TAU).rem_euclid(1.0);
        let halo_r = outer_r * (1.02 + t * 1.15);
        let halo_a = (1.0 - t).powi(2) * if hovered { 0.46 } else { 0.32 };
        if halo_a > 0.01
            && let Some(ring) =
                rounded_rect(cx - halo_r, cy - halo_r, halo_r * 2.0, halo_r * 2.0, halo_r)
        {
            let st = Stroke {
                width: 1.0 * s,
                ..Stroke::default()
            };
            pm.stroke_path(
                &ring,
                &solid(rgba(186, 230, 253, halo_a)),
                &st,
                Transform::identity(),
                None,
            );
        }
    }

    // Soft contact shadow grounding the rosette over the top edge of the pill.
    if with_contact {
        radial_glow(pm, cx, cy + 4.5 * s, outer_r * 1.15, Rgb(5, 8, 14), 0.40);
    }

    if let Some(rosette) = rosette_path(cx, cy, outer_r, phase) {
        let stops = vec![
            GradientStop::new(0.0, rgb(hi, 0.99)),
            GradientStop::new(0.5, rgb(mid, 0.97)),
            GradientStop::new(1.0, rgb(deep, 0.99)),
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
        // Top-left specular highlight.
        let spec_stops = vec![
            GradientStop::new(0.0, rgba(255, 255, 255, 0.48)),
            GradientStop::new(0.52, rgba(255, 255, 255, 0.08)),
            GradientStop::new(1.0, rgba(255, 255, 255, 0.0)),
        ];
        if let Some(spec) = RadialGradient::new(
            Point::from_xy(cx - outer_r * 0.30, cy - outer_r * 0.34),
            0.0,
            Point::from_xy(cx - outer_r * 0.30, cy - outer_r * 0.34),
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
        let rim = Stroke {
            width: 0.75 * s,
            ..Stroke::default()
        };
        pm.stroke_path(
            &rosette,
            &solid(rgba(255, 255, 255, 0.32)),
            &rim,
            Transform::identity(),
            None,
        );
    }

    // Crisp dark glass core inside the rosette.
    if let Some(core) = rounded_rect(cx - core_r, cy - core_r, core_r * 2.0, core_r * 2.0, core_r) {
        let stops = vec![
            GradientStop::new(0.0, rgba(22, 27, 38, 0.99)),
            GradientStop::new(0.65, rgba(9, 13, 20, 0.99)),
            GradientStop::new(1.0, rgba(3, 4, 8, 1.0)),
        ];
        if let Some(shader) = LinearGradient::new(
            Point::from_xy(cx - core_r, cy - core_r),
            Point::from_xy(cx + core_r, cy + core_r),
            stops,
            SpreadMode::Pad,
            Transform::identity(),
        ) {
            let p = Paint {
                shader,
                anti_alias: true,
                ..Paint::default()
            };
            pm.fill_path(&core, &p, FillRule::Winding, Transform::identity(), None);
        }
        let inner_rim = Stroke {
            width: 0.8 * s,
            ..Stroke::default()
        };
        pm.stroke_path(
            &core,
            &solid(rgba(255, 255, 255, 0.16)),
            &inner_rim,
            Transform::identity(),
            None,
        );
    }

    // Two-dart Wingmode mark.
    let mark_sz = 15.2 * s * hover_scale;
    draw_mark(
        pm,
        cx - mark_sz / 2.0,
        cy - mark_sz / 2.0,
        mark_sz,
        Rgb(255, 255, 255),
        wing,
    );
}

static FONT_SANS_REGULAR: LazyLock<FontRef<'static>> =
    LazyLock::new(|| FontRef::try_from_slice(fonts::SANS_REGULAR).expect("bundled font parses"));
static FONT_SANS_SEMIBOLD: LazyLock<FontRef<'static>> =
    LazyLock::new(|| FontRef::try_from_slice(fonts::SANS_SEMIBOLD).expect("bundled font parses"));
static FONT_MONO_REGULAR: LazyLock<FontRef<'static>> =
    LazyLock::new(|| FontRef::try_from_slice(fonts::MONO_REGULAR).expect("bundled font parses"));
static FONT_MONO_SEMIBOLD: LazyLock<FontRef<'static>> =
    LazyLock::new(|| FontRef::try_from_slice(fonts::MONO_SEMIBOLD).expect("bundled font parses"));

struct Txt<'f> {
    font: &'f FontRef<'static>,
    px: f32,
    tracking: f32,
}

impl<'f> Txt<'f> {
    fn sans(px: f32) -> Self {
        Self::new(&FONT_SANS_REGULAR, px, 0.0)
    }
    fn bold(px: f32) -> Self {
        Self::new(&FONT_SANS_SEMIBOLD, px, 0.0)
    }
    fn mono(px: f32) -> Self {
        Self::new(&FONT_MONO_REGULAR, px, 0.0)
    }
    fn mono_bold(px: f32) -> Self {
        Self::new(&FONT_MONO_SEMIBOLD, px, 0.05)
    }
    fn new(font: &'f FontRef<'static>, px: f32, tracking_em: f32) -> Self {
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
    fn cap_height(&self) -> f32 {
        let f = self.font.as_scaled(PxScale::from(self.px));
        let id = f.glyph_id('H');
        f.outline_glyph(id.with_scale(PxScale::from(self.px)))
            .map(|g| g.px_bounds().height())
            .unwrap_or(self.px * 0.7)
    }
    fn fit(&self, s: &str, max_w: f32) -> String {
        if self.width(s) <= max_w {
            return s.to_string();
        }
        let mut out = String::new();
        for ch in s.chars() {
            let mut next = out.clone();
            next.push(ch);
            next.push('…');
            if self.width(&next) > max_w {
                break;
            }
            out.push(ch);
        }
        out.push('…');
        out
    }
    fn draw_center_y(&self, pm: &mut Pixmap, s: &str, x: f32, cy: f32, c: Color) {
        let baseline = cy + self.cap_height() * 0.5;
        self.draw(pm, s, x, baseline, c);
    }
    fn draw(&self, pm: &mut Pixmap, s: &str, x: f32, y: f32, c: Color) {
        let scaled = self.font.as_scaled(PxScale::from(self.px));
        let (w, h) = (pm.width() as i32, pm.height() as i32);
        let data = pm.data_mut();
        let src_r = c.red();
        let src_g = c.green();
        let src_b = c.blue();
        let ca = c.alpha();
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
                    let a = (cov * ca).clamp(0.0, 1.0);
                    let i = (py as usize * w as usize + px as usize) * 4;
                    let inv = 1.0 - a;
                    data[i] = (src_r * a * 255.0 + data[i] as f32 * inv).round() as u8;
                    data[i + 1] = (src_g * a * 255.0 + data[i + 1] as f32 * inv).round() as u8;
                    data[i + 2] = (src_b * a * 255.0 + data[i + 2] as f32 * inv).round() as u8;
                    data[i + 3] = (255.0 * a + data[i + 3] as f32 * inv).round() as u8;
                });
            }
            pen += scaled.h_advance(id) + self.tracking;
            prev = Some(id);
        }
    }
}

fn live_dot(pm: &mut Pixmap, cx: f32, cy: f32, c: Rgb, s: f32, time_secs: f32, pulse: bool) {
    let a = if pulse {
        0.52 + 0.48 * (time_secs * TAU / 1.3).cos().abs()
    } else {
        1.0
    };
    radial_glow(pm, cx, cy, 8.5 * s, c, 0.55 * a);
    if let Some(p) = rounded_rect(cx - 3.25 * s, cy - 3.25 * s, 6.5 * s, 6.5 * s, 3.25 * s) {
        pm.fill_path(
            &p,
            &solid(rgb(c, a)),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

fn stop_puck(pm: &mut Pixmap, cx: f32, cy: f32, s: f32, hovered: bool) {
    let r = (if hovered { 11.8 } else { 11.0 }) * s;
    let fill = if hovered {
        rgba(255, 255, 255, 1.0)
    } else {
        rgba(242, 245, 249, 0.98)
    };
    if let Some(circle) = rounded_rect(cx - r, cy - r, r * 2.0, r * 2.0, r) {
        pm.fill_path(
            &circle,
            &solid(fill),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
    let sq = 7.0 * s;
    if let Some(rect) = rounded_rect(cx - sq / 2.0, cy - sq / 2.0, sq, sq, 2.0 * s) {
        pm.fill_path(
            &rect,
            &solid(rgba(11, 15, 23, 1.0)),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

fn send_puck(pm: &mut Pixmap, cx: f32, cy: f32, s: f32, hovered: bool, a: f32) {
    let r = (if hovered { 12.8 } else { 12.0 }) * s;
    let fill = if hovered {
        rgba(255, 255, 255, a)
    } else {
        rgba(242, 245, 249, 0.98 * a)
    };
    if let Some(circle) = rounded_rect(cx - r, cy - r, r * 2.0, r * 2.0, r) {
        pm.fill_path(
            &circle,
            &solid(fill),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
    // Crisp upward arrow icon.
    let mut pb = PathBuilder::new();
    pb.move_to(cx, cy - 4.4 * s);
    pb.line_to(cx, cy + 4.4 * s);
    pb.move_to(cx - 3.6 * s, cy - 1.0 * s);
    pb.line_to(cx, cy - 4.4 * s);
    pb.line_to(cx + 3.6 * s, cy - 1.0 * s);
    if let Some(path) = pb.finish() {
        let st = Stroke {
            width: 1.8 * s,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        pm.stroke_path(
            &path,
            &solid(rgba(11, 15, 23, a)),
            &st,
            Transform::identity(),
            None,
        );
    }
}

fn draw_icon_mic(pm: &mut Pixmap, cx: f32, cy: f32, s: f32, c: Color) {
    let st = Stroke {
        width: 1.45 * s,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    if let Some(body) = rounded_rect(cx - 2.3 * s, cy - 5.2 * s, 4.6 * s, 7.2 * s, 2.3 * s) {
        pm.stroke_path(&body, &solid(c), &st, Transform::identity(), None);
    }
    let mut pb = PathBuilder::new();
    pb.move_to(cx - 4.5 * s, cy - 0.5 * s);
    pb.cubic_to(
        cx - 4.5 * s,
        cy + 4.2 * s,
        cx + 4.5 * s,
        cy + 4.2 * s,
        cx + 4.5 * s,
        cy - 0.5 * s,
    );
    pb.move_to(cx, cy + 3.1 * s);
    pb.line_to(cx, cy + 5.6 * s);
    if let Some(arc) = pb.finish() {
        pm.stroke_path(&arc, &solid(c), &st, Transform::identity(), None);
    }
}

fn draw_icon_history(pm: &mut Pixmap, cx: f32, cy: f32, s: f32, c: Color) {
    let st = Stroke {
        width: 1.45 * s,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    if let Some(ring) = rounded_rect(cx - 4.8 * s, cy - 4.8 * s, 9.6 * s, 9.6 * s, 4.8 * s) {
        pm.stroke_path(&ring, &solid(c), &st, Transform::identity(), None);
    }
    let mut pb = PathBuilder::new();
    pb.move_to(cx, cy - 2.8 * s);
    pb.line_to(cx, cy + 0.3 * s);
    pb.line_to(cx + 2.3 * s, cy + 1.7 * s);
    if let Some(hands) = pb.finish() {
        pm.stroke_path(&hands, &solid(c), &st, Transform::identity(), None);
    }
}

fn draw_icon_settings(pm: &mut Pixmap, cx: f32, cy: f32, s: f32, c: Color) {
    let st = Stroke {
        width: 1.4 * s,
        line_cap: LineCap::Round,
        ..Stroke::default()
    };
    let mut pb = PathBuilder::new();
    pb.move_to(cx - 4.8 * s, cy - 2.5 * s);
    pb.line_to(cx + 4.8 * s, cy - 2.5 * s);
    pb.move_to(cx - 4.8 * s, cy + 2.5 * s);
    pb.line_to(cx + 4.8 * s, cy + 2.5 * s);
    if let Some(lines) = pb.finish() {
        pm.stroke_path(&lines, &solid(c), &st, Transform::identity(), None);
    }
    for (dx, dy) in [(-1.8 * s, -2.5 * s), (2.0 * s, 2.5 * s)] {
        if let Some(knob) = rounded_rect(
            cx + dx - 1.9 * s,
            cy + dy - 1.9 * s,
            3.8 * s,
            3.8 * s,
            1.9 * s,
        ) {
            pm.fill_path(
                &knob,
                &solid(rgba(14, 18, 28, 1.0)),
                FillRule::Winding,
                Transform::identity(),
                None,
            );
            pm.stroke_path(&knob, &solid(c), &st, Transform::identity(), None);
        }
    }
}

fn draw_waveform(pm: &mut Pixmap, x: f32, cy: f32, s: f32, time_secs: f32, level: f32) {
    let delays = [0.0f32, 0.12, 0.24, 0.08, 0.31, 0.17, 0.05, 0.22, 0.14];
    for (i, d) in delays.iter().enumerate() {
        let wave = ((time_secs + d) * TAU / 0.95).sin().abs();
        let amp = (0.28 + 0.72 * wave) * (0.45 + 0.55 * level.clamp(0.0, 1.0));
        let bh = (14.0 * amp).max(3.0) * s;
        let bx = x + i as f32 * 4.5 * s;
        if let Some(bar) = rounded_rect(bx, cy - bh / 2.0, 2.0 * s, bh, 1.0 * s) {
            pm.fill_path(
                &bar,
                &solid(rgba(125, 211, 252, 0.95)),
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_countdown_ring(
    pm: &mut Pixmap,
    cx: f32,
    cy: f32,
    r: f32,
    s: f32,
    frac: f32,
    label: &str,
    tone: Rgb,
) {
    let track = Stroke {
        width: 2.0 * s,
        ..Stroke::default()
    };
    if let Some(circle) = rounded_rect(cx - r, cy - r, r * 2.0, r * 2.0, r) {
        pm.stroke_path(
            &circle,
            &solid(rgba(255, 255, 255, 0.13)),
            &track,
            Transform::identity(),
            None,
        );
    }
    let sweep = TAU * frac.clamp(0.0, 1.0);
    if sweep > 0.05 {
        let segs = 40;
        let mut pb = PathBuilder::new();
        for i in 0..=segs {
            let a = -FRAC_PI_2 + sweep * (i as f32 / segs as f32);
            let px = cx + a.cos() * r;
            let py = cy + a.sin() * r;
            if i == 0 {
                pb.move_to(px, py);
            } else {
                pb.line_to(px, py);
            }
        }
        if let Some(arc) = pb.finish() {
            let st = Stroke {
                width: 2.2 * s,
                line_cap: LineCap::Round,
                ..Stroke::default()
            };
            pm.stroke_path(
                &arc,
                &solid(rgb(tone, 0.98)),
                &st,
                Transform::identity(),
                None,
            );
        }
    }
    let font = Txt::mono_bold(8.5 * s);
    let tw = font.width(label);
    font.draw_center_y(pm, label, cx - tw / 2.0, cy, rgba(238, 242, 247, 0.98));
}

#[derive(Clone, Copy)]
enum PillBtnStyle {
    Primary,
    Danger,
    Soft,
    Ghost,
}

#[allow(clippy::too_many_arguments)]
fn draw_pill_button(
    pm: &mut Pixmap,
    x: f32,
    y: f32,
    h: f32,
    label: &str,
    font_px: f32,
    pad_x: f32,
    style: PillBtnStyle,
    hovered: bool,
    enabled: bool,
    s: f32,
) -> f32 {
    let font = Txt::bold(font_px * s);
    let w = pad_x * 2.0 * s + font.width(label);
    let a = if enabled { 1.0 } else { 0.45 };
    let (fill, rim, ink) = match style {
        PillBtnStyle::Primary => (
            if hovered && enabled {
                rgba(255, 255, 255, a)
            } else {
                rgba(248, 250, 252, a)
            },
            rgba(255, 255, 255, 0.0),
            rgba(11, 15, 23, a),
        ),
        PillBtnStyle::Danger => (
            if hovered && enabled {
                rgba(255, 112, 102, a)
            } else {
                rgba(255, 92, 92, a)
            },
            rgba(255, 255, 255, 0.0),
            rgba(22, 6, 8, a),
        ),
        PillBtnStyle::Soft => (
            rgba(
                255,
                255,
                255,
                if hovered && enabled { 0.16 } else { 0.10 } * a,
            ),
            rgba(
                255,
                255,
                255,
                if hovered && enabled { 0.22 } else { 0.13 } * a,
            ),
            rgba(241, 245, 249, 0.96 * a),
        ),
        PillBtnStyle::Ghost => (
            rgba(255, 255, 255, if hovered && enabled { 0.08 } else { 0.0 }),
            rgba(255, 255, 255, 0.0),
            rgba(
                241,
                245,
                249,
                if hovered && enabled { 0.96 } else { 0.64 } * a,
            ),
        ),
    };
    if let Some(p) = rounded_rect(x, y, w, h, h / 2.0) {
        if fill.alpha() > 0.005 {
            pm.fill_path(
                &p,
                &solid(fill),
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
        if rim.alpha() > 0.005 {
            let st = Stroke {
                width: 1.0 * s,
                ..Stroke::default()
            };
            pm.stroke_path(&p, &solid(rim), &st, Transform::identity(), None);
        }
    }
    let tw = font.width(label);
    font.draw_center_y(pm, label, x + (w - tw) / 2.0, y + h / 2.0, ink);
    w
}

/// Renders a single logical-space frame of the 1:1 Aero Liquid UI into a transparent RGBA pixmap.
pub fn render_aero(snap: &AeroSnapshot) -> Option<AeroFrame> {
    let s = snap.scale.max(0.5);
    let mut hits = Vec::new();

    // Pre-measure layouts so the canvas fits tightly around the islands + soft drop shadows.
    let mut width_l = CARD_WIDTH + PAD_X * 2.0;
    let mut height_l = PAD_TOP + ORB_SIZE + PAD_BOTTOM;

    let orb_cy_l = PAD_TOP + ORB_RADIUS;
    let pill_top_l = PAD_TOP + ORB_SIZE - ORB_OVERLAP;

    // Pre-wrap chapter beads and trace lines for Expanded.
    struct BeadLayout {
        text: String,
        kind: BeadKind,
        x: f32,
        y: f32,
        w: f32,
    }
    let mut bead_rows_h = 0.0f32;
    let mut beads_w = 0.0f32;
    let mut bead_layouts: Vec<BeadLayout> = Vec::new();

    if let AeroView::Expanded {
        beads,
        show_trace,
        trace_lines,
        ..
    } = &snap.view
    {
        if !beads.is_empty() {
            let bfont = Txt::sans(11.5);
            let bfont_b = Txt::bold(11.5);
            let max_row_w = 396.0;
            let gap = 6.0;
            let pad = 5.0;
            let bh = 23.0;
            let mut cur_x = 0.0f32;
            let mut cur_y = 0.0f32;
            let mut row_max = 0.0f32;
            let mut rows: Vec<Vec<(String, BeadKind, f32)>> = vec![Vec::new()];
            for b in beads {
                let f = if b.kind == BeadKind::Now {
                    &bfont_b
                } else {
                    &bfont
                };
                let label = f.fit(&b.text, 165.0);
                let bw = 10.0 + 7.0 + 6.0 + f.width(&label) + 10.0;
                let need = if cur_x > 0.0 { cur_x + gap + bw } else { bw };
                if cur_x > 0.0 && need > max_row_w {
                    row_max = row_max.max(cur_x);
                    cur_x = 0.0;
                    cur_y += bh + gap;
                    rows.push(Vec::new());
                }
                if cur_x > 0.0 {
                    cur_x += gap;
                }
                rows.last_mut().unwrap().push((label, b.kind, bw));
                cur_x += bw;
            }
            row_max = row_max.max(cur_x);
            beads_w = row_max + pad * 2.0;
            bead_rows_h = cur_y + bh + pad * 2.0;
            // Center each row inside the beads pill.
            for (ri, ritems) in rows.iter().enumerate() {
                let rw: f32 = ritems.iter().map(|i| i.2).sum::<f32>()
                    + gap * ritems.len().saturating_sub(1) as f32;
                let mut rx = (beads_w - rw) / 2.0;
                let ry = pad + ri as f32 * (bh + gap);
                for (text, kind, bw) in ritems {
                    bead_layouts.push(BeadLayout {
                        text: text.clone(),
                        kind: *kind,
                        x: rx,
                        y: ry,
                        w: *bw,
                    });
                    rx += bw + gap;
                }
            }
        }
        let mut h = pill_top_l + PILL_HEIGHT + 10.0;
        if bead_rows_h > 0.0 {
            h += bead_rows_h + 8.0;
        }
        let mut card_h = 46.0;
        if matches!(
            &snap.view,
            AeroView::Expanded {
                whisper_sub: Some(_),
                ..
            }
        ) {
            card_h += 18.0;
        }
        if *show_trace && !trace_lines.is_empty() {
            let shown = trace_lines.len().min(6) as f32;
            card_h += 10.0 + 14.0 + shown * 15.0;
        }
        card_h += 32.0; // bottom mini pill actions row
        height_l = h + card_h + PAD_BOTTOM;
        width_l = CARD_WIDTH.max(beads_w) + PAD_X * 2.0;
    }

    match &snap.view {
        AeroView::Idle { reveal, .. } => {
            if *reveal > 0.02 {
                height_l = pill_top_l + DRAWER_HEIGHT + PAD_BOTTOM;
            } else {
                height_l = PAD_TOP + ORB_SIZE + PAD_BOTTOM;
            }
        }
        AeroView::Listening { .. } | AeroView::Flying { .. } | AeroView::Done { .. } => {
            height_l = pill_top_l + PILL_HEIGHT + PAD_BOTTOM;
        }
        AeroView::Hold { hold } => {
            let mut card_h = 66.0 + 40.0; // header + action pills
            if !hold.detail.is_empty() {
                card_h += 36.0;
            }
            height_l = pill_top_l + PILL_HEIGHT + 10.0 + card_h + PAD_BOTTOM;
        }
        AeroView::Expanded { .. } => {}
    }

    let orb_cx_l = width_l / 2.0;
    let px_w = (width_l * s).ceil().max(1.0) as u32;
    let px_h = (height_l * s).ceil().max(1.0) as u32;
    let mut pm = Pixmap::new(px_w, px_h)?;

    let cx = orb_cx_l * s;
    let orb_cy = orb_cy_l * s;
    let pill_y = pill_top_l * s;

    hits.push(HitTarget {
        id: AeroHit::Orb,
        rect: (
            orb_cx_l - ORB_RADIUS - 10.0,
            orb_cy_l - ORB_RADIUS - 8.0,
            ORB_SIZE + 20.0,
            ORB_SIZE + 16.0,
        ),
    });

    // Draw islands UNDER the rosette so the sculpted rosette kisses and overlaps the top edge!
    match &snap.view {
        AeroView::Idle {
            reveal,
            task,
            live,
            focused,
            caret_on,
        } => {
            let rev = reveal.clamp(0.0, 1.0);
            if rev > 0.02 {
                // Smooth morph reveal matching CSS `scaleX(0.24) translateY(-16px) -> scaleX(1)`.
                let ease = 1.0 - (1.0 - rev).powi(3);
                let w_l = CARD_WIDTH * (0.34 + 0.66 * ease);
                let h_l = DRAWER_HEIGHT * (0.72 + 0.28 * ease);
                let x_l = orb_cx_l - w_l / 2.0;
                let y_l = pill_top_l - (1.0 - ease) * 14.0;
                draw_glass(
                    &mut pm,
                    x_l * s,
                    y_l * s,
                    w_l * s,
                    h_l * s,
                    (h_l / 2.0) * s,
                    s,
                    0.82,
                    0.18,
                    1.0,
                    ease,
                );
                if ease > 0.55 {
                    let ta = ((ease - 0.55) / 0.45).clamp(0.0, 1.0);
                    let mid_y = (y_l + h_l / 2.0) * s;
                    let right_end = x_l + w_l - 9.0;

                    // Send puck (`24x24` bright circle with upward arrow).
                    let send_cx = right_end - 12.0;
                    send_puck(
                        &mut pm,
                        send_cx * s,
                        mid_y,
                        s,
                        snap.hovered == Some(AeroHit::Send),
                        ta,
                    );
                    hits.push(HitTarget {
                        id: AeroHit::Send,
                        rect: (send_cx - 13.0, y_l + 6.0, 26.0, 30.0),
                    });

                    // Subtle icon cluster (settings, history, mic).
                    let set_cx = send_cx - 28.0;
                    let hist_cx = set_cx - 24.0;
                    let mic_cx = hist_cx - 24.0;
                    let ico_col = |h: AeroHit| {
                        rgba(
                            241,
                            245,
                            249,
                            if snap.hovered == Some(h) { 0.96 } else { 0.52 } * ta,
                        )
                    };
                    draw_icon_settings(&mut pm, set_cx * s, mid_y, s, ico_col(AeroHit::Settings));
                    draw_icon_history(&mut pm, hist_cx * s, mid_y, s, ico_col(AeroHit::History));
                    draw_icon_mic(&mut pm, mic_cx * s, mid_y, s, ico_col(AeroHit::Mic));
                    hits.push(HitTarget {
                        id: AeroHit::Settings,
                        rect: (set_cx - 11.0, y_l + 8.0, 22.0, 26.0),
                    });
                    hits.push(HitTarget {
                        id: AeroHit::History,
                        rect: (hist_cx - 11.0, y_l + 8.0, 22.0, 26.0),
                    });
                    hits.push(HitTarget {
                        id: AeroHit::Mic,
                        rect: (mic_cx - 11.0, y_l + 8.0, 22.0, 26.0),
                    });

                    // Subtle mode chip (`FLY` / `PREVIEW`).
                    let mode_txt = if *live { "FLY" } else { "PREVIEW" };
                    let mfont = Txt::mono_bold(9.8 * s);
                    let mw = mfont.width(mode_txt) / s + 16.0;
                    let mx = mic_cx - 14.0 - mw;
                    let mh = 22.0;
                    let my = y_l + (h_l - mh) / 2.0;
                    if let Some(chip) = rounded_rect(mx * s, my * s, mw * s, mh * s, (mh / 2.0) * s)
                    {
                        let hov = snap.hovered == Some(AeroHit::ModeToggle);
                        let bg = if *live {
                            rgba(255, 255, 255, if hov { 0.14 } else { 0.08 } * ta)
                        } else {
                            rgba(125, 211, 252, if hov { 0.22 } else { 0.13 } * ta)
                        };
                        pm.fill_path(
                            &chip,
                            &solid(bg),
                            FillRule::Winding,
                            Transform::identity(),
                            None,
                        );
                    }
                    mfont.draw_center_y(
                        &mut pm,
                        mode_txt,
                        (mx + 8.0) * s,
                        mid_y,
                        if *live {
                            rgba(255, 255, 255, 0.72 * ta)
                        } else {
                            rgba(186, 230, 253, 0.92 * ta)
                        },
                    );
                    hits.push(HitTarget {
                        id: AeroHit::ModeToggle,
                        rect: (mx, my, mw, mh),
                    });

                    // Input field on the left.
                    let in_x = x_l + 17.0;
                    let in_max_w = (mx - in_x - 8.0).max(40.0);
                    let tfont = Txt::sans(13.0 * s);
                    if task.is_empty() {
                        tfont.draw_center_y(
                            &mut pm,
                            "Ask Wingmode…",
                            in_x * s,
                            mid_y,
                            rgba(241, 245, 249, 0.56 * ta),
                        );
                        if *focused
                            && *caret_on
                            && let Some(c) = rounded_rect(
                                (in_x - 3.5) * s,
                                mid_y - 7.5 * s,
                                1.5 * s,
                                15.0 * s,
                                0.75 * s,
                            )
                        {
                            pm.fill_path(
                                &c,
                                &solid(rgba(200, 255, 61, 0.95)),
                                FillRule::Winding,
                                Transform::identity(),
                                None,
                            );
                        }
                    } else {
                        // Tail-fit typed text so the end (where caret sits) stays visible.
                        let mut shown = task.as_str();
                        while tfont.width(shown) > in_max_w * s && !shown.is_empty() {
                            let mut chars = shown.chars();
                            chars.next();
                            shown = chars.as_str();
                        }
                        tfont.draw_center_y(
                            &mut pm,
                            shown,
                            in_x * s,
                            mid_y,
                            rgba(243, 246, 251, 0.98 * ta),
                        );
                        if *focused && *caret_on {
                            let cx_caret = in_x * s + tfont.width(shown) + 1.5 * s;
                            if let Some(c) =
                                rounded_rect(cx_caret, mid_y - 7.5 * s, 1.5 * s, 15.0 * s, 0.75 * s)
                            {
                                pm.fill_path(
                                    &c,
                                    &solid(rgba(200, 255, 61, 0.95)),
                                    FillRule::Winding,
                                    Transform::identity(),
                                    None,
                                );
                            }
                        }
                    }
                    hits.push(HitTarget {
                        id: AeroHit::Input,
                        rect: (x_l, y_l, mx - x_l, h_l),
                    });
                }
            }
            let orb_tone = Tone::Idle;
            draw_rosette(
                &mut pm,
                orb_tone,
                cx,
                orb_cy,
                s,
                snap.phase,
                snap.orb_hovered || rev > 0.25,
                rev > 0.2,
            );
        }

        AeroView::Listening {
            transcribing,
            level,
        } => {
            let title = if *transcribing {
                "Transcribing"
            } else {
                "Listening"
            };
            let bfont = Txt::bold(13.0 * s);
            let tw = bfont.width(title) / s;
            let wave_w = if *transcribing { 0.0 } else { 40.0 };
            let w_l = 14.0
                + 6.5
                + 9.0
                + tw
                + if *transcribing { 0.0 } else { 11.0 + wave_w }
                + 11.0
                + 22.0
                + 7.0;
            let x_l = orb_cx_l - w_l / 2.0;
            let mid_y = pill_y + (PILL_HEIGHT / 2.0) * s;
            draw_glass(
                &mut pm,
                x_l * s,
                pill_y,
                w_l * s,
                PILL_HEIGHT * s,
                (PILL_HEIGHT / 2.0) * s,
                s,
                0.80,
                0.17,
                1.0,
                1.0,
            );
            live_dot(
                &mut pm,
                (x_l + 17.25) * s,
                mid_y,
                Rgb(125, 211, 252),
                s,
                snap.time_secs,
                true,
            );
            bfont.draw_center_y(
                &mut pm,
                title,
                (x_l + 29.5) * s,
                mid_y,
                rgba(243, 246, 251, 0.98),
            );
            if !*transcribing {
                draw_waveform(
                    &mut pm,
                    (x_l + 29.5 + tw + 11.0) * s,
                    mid_y,
                    s,
                    snap.time_secs,
                    *level,
                );
            }
            let stop_cx = x_l + w_l - 7.0 - 11.0;
            stop_puck(
                &mut pm,
                stop_cx * s,
                mid_y,
                s,
                snap.hovered == Some(AeroHit::Stop),
            );
            hits.push(HitTarget {
                id: AeroHit::Stop,
                rect: (stop_cx - 12.0, pill_top_l + 4.0, 24.0, 28.0),
            });
            draw_rosette(
                &mut pm,
                Tone::Ice,
                cx,
                orb_cy,
                s,
                snap.phase,
                snap.orb_hovered,
                true,
            );
        }

        AeroView::Flying { waypoint } => {
            let bfont = Txt::bold(13.0 * s);
            let mfont = Txt::sans(13.0 * s);
            let lead = "Flying";
            let wp_fit = mfont.fit(waypoint, 190.0 * s);
            let lead_w = bfont.width(lead) / s;
            let sep_w = if wp_fit.is_empty() {
                0.0
            } else {
                mfont.width(" · ") / s + mfont.width(&wp_fit) / s
            };
            let w_l = 14.0 + 6.5 + 9.0 + lead_w + sep_w + 12.0 + 22.0 + 7.0;
            let x_l = orb_cx_l - w_l / 2.0;
            let mid_y = pill_y + (PILL_HEIGHT / 2.0) * s;
            let pill_hov = snap.hovered == Some(AeroHit::PillBody);
            draw_glass(
                &mut pm,
                x_l * s,
                pill_y,
                w_l * s,
                PILL_HEIGHT * s,
                (PILL_HEIGHT / 2.0) * s,
                s,
                if pill_hov { 0.86 } else { 0.80 },
                if pill_hov { 0.24 } else { 0.17 },
                1.0,
                1.0,
            );
            live_dot(
                &mut pm,
                (x_l + 17.25) * s,
                mid_y,
                Rgb(163, 230, 53),
                s,
                snap.time_secs,
                true,
            );
            bfont.draw_center_y(
                &mut pm,
                lead,
                (x_l + 29.5) * s,
                mid_y,
                rgba(243, 246, 251, 0.98),
            );
            if !wp_fit.is_empty() {
                mfont.draw_center_y(
                    &mut pm,
                    &format!(" · {wp_fit}"),
                    (x_l + 29.5 + lead_w) * s,
                    mid_y,
                    rgba(241, 245, 249, 0.62),
                );
            }
            let stop_cx = x_l + w_l - 7.0 - 11.0;
            hits.push(HitTarget {
                id: AeroHit::PillBody,
                rect: (x_l, pill_top_l, stop_cx - 12.0 - x_l, PILL_HEIGHT),
            });
            stop_puck(
                &mut pm,
                stop_cx * s,
                mid_y,
                s,
                snap.hovered == Some(AeroHit::Stop),
            );
            hits.push(HitTarget {
                id: AeroHit::Stop,
                rect: (stop_cx - 12.0, pill_top_l + 4.0, 24.0, 28.0),
            });
            draw_rosette(
                &mut pm,
                Tone::Fly,
                cx,
                orb_cy,
                s,
                snap.phase,
                snap.orb_hovered,
                true,
            );
        }

        AeroView::Done { summary } => {
            let bfont = Txt::bold(13.0 * s);
            let mfont = Txt::sans(13.0 * s);
            let lead = "Done";
            let sum_fit = mfont.fit(summary, 240.0 * s);
            let lead_w = bfont.width(lead) / s;
            let sep_w = if sum_fit.is_empty() {
                0.0
            } else {
                mfont.width(" · ") / s + mfont.width(&sum_fit) / s
            };
            let w_l = 14.0 + 7.0 + 9.0 + lead_w + sep_w + 15.0;
            let x_l = orb_cx_l - w_l / 2.0;
            let mid_y = pill_y + (PILL_HEIGHT / 2.0) * s;
            let pill_hov = snap.hovered == Some(AeroHit::PillBody);
            draw_glass(
                &mut pm,
                x_l * s,
                pill_y,
                w_l * s,
                PILL_HEIGHT * s,
                (PILL_HEIGHT / 2.0) * s,
                s,
                if pill_hov { 0.86 } else { 0.80 },
                if pill_hov { 0.24 } else { 0.17 },
                1.0,
                1.0,
            );
            live_dot(
                &mut pm,
                (x_l + 17.5) * s,
                mid_y,
                Rgb(52, 211, 153),
                s,
                snap.time_secs,
                false,
            );
            bfont.draw_center_y(
                &mut pm,
                lead,
                (x_l + 30.0) * s,
                mid_y,
                rgba(243, 246, 251, 0.98),
            );
            if !sum_fit.is_empty() {
                mfont.draw_center_y(
                    &mut pm,
                    &format!(" · {sum_fit}"),
                    (x_l + 30.0 + lead_w) * s,
                    mid_y,
                    rgba(241, 245, 249, 0.62),
                );
            }
            hits.push(HitTarget {
                id: AeroHit::PillBody,
                rect: (x_l, pill_top_l, w_l, PILL_HEIGHT),
            });
            draw_rosette(
                &mut pm,
                Tone::Done,
                cx,
                orb_cy,
                s,
                snap.phase,
                snap.orb_hovered,
                true,
            );
        }

        AeroView::Expanded {
            title,
            meta,
            whisper,
            whisper_sub,
            telemetry,
            show_trace,
            trace_lines,
            copied,
            primary_action,
            done_tone,
            error_tone,
            flying,
            ..
        } => {
            let dot_rgb = if *error_tone {
                Rgb(255, 112, 102)
            } else if *done_tone {
                Rgb(52, 211, 153)
            } else {
                Rgb(163, 230, 53)
            };
            let orb_tone = if *done_tone {
                Tone::Done
            } else if *error_tone {
                Tone::Ice
            } else {
                Tone::Fly
            };
            // Island 1: compact top status pill.
            let bfont = Txt::bold(13.0 * s);
            let mfont = Txt::sans(13.0 * s);
            let t_fit = bfont.fit(title, 185.0 * s);
            let m_fit = mfont.fit(meta, 110.0 * s);
            let tw = bfont.width(&t_fit) / s;
            let mw = if m_fit.is_empty() {
                0.0
            } else {
                mfont.width(" · ") / s + mfont.width(&m_fit) / s
            };
            let right_stop = if *flying { 11.0 + 22.0 + 7.0 } else { 15.0 };
            let pw = 14.0 + 6.5 + 9.0 + tw + mw + right_stop;
            let px = orb_cx_l - pw / 2.0;
            let mid_y = pill_y + (PILL_HEIGHT / 2.0) * s;
            let pill_hov = snap.hovered == Some(AeroHit::PillBody);
            draw_glass(
                &mut pm,
                px * s,
                pill_y,
                pw * s,
                PILL_HEIGHT * s,
                (PILL_HEIGHT / 2.0) * s,
                s,
                if pill_hov { 0.86 } else { 0.80 },
                if pill_hov { 0.24 } else { 0.17 },
                1.0,
                1.0,
            );
            live_dot(
                &mut pm,
                (px + 17.25) * s,
                mid_y,
                dot_rgb,
                s,
                snap.time_secs,
                *flying,
            );
            bfont.draw_center_y(
                &mut pm,
                &t_fit,
                (px + 29.5) * s,
                mid_y,
                rgba(243, 246, 251, 0.98),
            );
            if !m_fit.is_empty() {
                mfont.draw_center_y(
                    &mut pm,
                    &format!(" · {m_fit}"),
                    (px + 29.5 + tw) * s,
                    mid_y,
                    rgba(241, 245, 249, 0.62),
                );
            }
            if *flying {
                let stop_cx = px + pw - 7.0 - 11.0;
                hits.push(HitTarget {
                    id: AeroHit::PillBody,
                    rect: (px, pill_top_l, stop_cx - 12.0 - px, PILL_HEIGHT),
                });
                stop_puck(
                    &mut pm,
                    stop_cx * s,
                    mid_y,
                    s,
                    snap.hovered == Some(AeroHit::Stop),
                );
                hits.push(HitTarget {
                    id: AeroHit::Stop,
                    rect: (stop_cx - 12.0, pill_top_l + 4.0, 24.0, 28.0),
                });
            } else {
                hits.push(HitTarget {
                    id: AeroHit::PillBody,
                    rect: (px, pill_top_l, pw, PILL_HEIGHT),
                });
            }

            let mut cur_y_l = pill_top_l + PILL_HEIGHT + 10.0;

            // Island 2: Detached floating chapter beads pill (transparent gap above & below!).
            if bead_rows_h > 0.0 {
                let bx = orb_cx_l - beads_w / 2.0;
                let br = if bead_rows_h > 42.0 {
                    16.0
                } else {
                    bead_rows_h / 2.0
                };
                draw_glass(
                    &mut pm,
                    bx * s,
                    cur_y_l * s,
                    beads_w * s,
                    bead_rows_h * s,
                    br * s,
                    s,
                    0.68,
                    0.12,
                    0.78,
                    1.0,
                );
                let bf = Txt::sans(11.5 * s);
                let bfb = Txt::bold(11.5 * s);
                for bl in &bead_layouts {
                    let rx = (bx + bl.x) * s;
                    let ry = (cur_y_l + bl.y) * s;
                    let rw = bl.w * s;
                    let rh = 23.0 * s;
                    if bl.kind == BeadKind::Now
                        && let Some(pill) = rounded_rect(rx, ry, rw, rh, rh / 2.0)
                    {
                        pm.fill_path(
                            &pill,
                            &solid(rgba(163, 230, 53, 0.16)),
                            FillRule::Winding,
                            Transform::identity(),
                            None,
                        );
                        let st = Stroke {
                            width: 1.0 * s,
                            ..Stroke::default()
                        };
                        pm.stroke_path(
                            &pill,
                            &solid(rgba(163, 230, 53, 0.40)),
                            &st,
                            Transform::identity(),
                            None,
                        );
                    }
                    let (dot_c, ink, use_bold) = match bl.kind {
                        BeadKind::Done => (Rgb(186, 230, 253), rgba(186, 230, 253, 0.92), false),
                        BeadKind::Now => (Rgb(163, 230, 53), rgba(236, 252, 203, 0.99), true),
                        BeadKind::Next => (Rgb(148, 163, 184), rgba(241, 245, 249, 0.56), false),
                    };
                    let dot_cx = rx + 12.5 * s;
                    let dot_cy = ry + rh / 2.0;
                    if bl.kind == BeadKind::Now {
                        radial_glow(&mut pm, dot_cx, dot_cy, 7.5 * s, dot_c, 0.55);
                    }
                    if let Some(d) = rounded_rect(
                        dot_cx - 3.0 * s,
                        dot_cy - 3.0 * s,
                        6.0 * s,
                        6.0 * s,
                        3.0 * s,
                    ) {
                        pm.fill_path(
                            &d,
                            &solid(rgb(dot_c, 0.96)),
                            FillRule::Winding,
                            Transform::identity(),
                            None,
                        );
                    }
                    let font = if use_bold { &bfb } else { &bf };
                    font.draw_center_y(&mut pm, &bl.text, rx + 21.0 * s, dot_cy, ink);
                }
                cur_y_l += bead_rows_h + 8.0;
            }

            // Island 3: Detached `22px` rounded glass whisper card.
            let card_x_l = orb_cx_l - CARD_WIDTH / 2.0;
            let mut card_h_l = 46.0;
            if whisper_sub.is_some() {
                card_h_l += 18.0;
            }
            let trace_shown: &[String] = if *show_trace && !trace_lines.is_empty() {
                let start = trace_lines.len().saturating_sub(6);
                &trace_lines[start..]
            } else {
                &[]
            };
            if !trace_shown.is_empty() {
                card_h_l += 10.0 + 14.0 + trace_shown.len() as f32 * 15.0;
            }
            card_h_l += 32.0;

            draw_glass(
                &mut pm,
                card_x_l * s,
                cur_y_l * s,
                CARD_WIDTH * s,
                card_h_l * s,
                22.0 * s,
                s,
                0.84,
                0.14,
                1.05,
                1.0,
            );

            let pad_in = 16.0;
            let row_y = cur_y_l + 22.0;
            let tel_font = Txt::mono(11.0 * s);
            let tel_w = tel_font.width(telemetry) / s;
            let w_font = Txt::bold(12.5 * s);
            let w_fit = w_font.fit(whisper, (CARD_WIDTH - pad_in * 2.0 - tel_w - 14.0) * s);
            w_font.draw_center_y(
                &mut pm,
                &w_fit,
                (card_x_l + pad_in) * s,
                row_y * s,
                if *error_tone {
                    rgba(255, 138, 128, 0.98)
                } else {
                    rgba(248, 250, 252, 0.98)
                },
            );
            if !telemetry.is_empty() {
                tel_font.draw_center_y(
                    &mut pm,
                    telemetry,
                    (card_x_l + CARD_WIDTH - pad_in - tel_w) * s,
                    row_y * s,
                    rgba(186, 230, 253, 0.74),
                );
            }
            let mut inner_y = cur_y_l + 40.0;
            if let Some(sub) = whisper_sub {
                let sfont = Txt::sans(12.0 * s);
                let s_fit = sfont.fit(sub, (CARD_WIDTH - pad_in * 2.0) * s);
                sfont.draw_center_y(
                    &mut pm,
                    &s_fit,
                    (card_x_l + pad_in) * s,
                    (inner_y + 4.0) * s,
                    rgba(226, 232, 240, 0.66),
                );
                inner_y += 18.0;
            }
            if !trace_shown.is_empty() {
                let tx = card_x_l + pad_in;
                let tw = CARD_WIDTH - pad_in * 2.0;
                let th = 14.0 + trace_shown.len() as f32 * 15.0;
                if let Some(box_p) = rounded_rect(tx * s, inner_y * s, tw * s, th * s, 12.0 * s) {
                    pm.fill_path(
                        &box_p,
                        &solid(rgba(0, 0, 0, 0.30)),
                        FillRule::Winding,
                        Transform::identity(),
                        None,
                    );
                    let st = Stroke {
                        width: 1.0 * s,
                        ..Stroke::default()
                    };
                    pm.stroke_path(
                        &box_p,
                        &solid(rgba(255, 255, 255, 0.06)),
                        &st,
                        Transform::identity(),
                        None,
                    );
                }
                let mf = Txt::mono(10.8 * s);
                for (i, line) in trace_shown.iter().enumerate() {
                    let lf = mf.fit(line, (tw - 20.0) * s);
                    mf.draw_center_y(
                        &mut pm,
                        &lf,
                        (tx + 10.0) * s,
                        (inner_y + 13.0 + i as f32 * 15.0) * s,
                        rgba(186, 230, 253, 0.78),
                    );
                }
                inner_y += th + 10.0;
            }

            // Bottom subtle full-pill micro controls row.
            let btn_y = inner_y + 2.0;
            let mut bx = card_x_l + pad_in;
            if let Some(label) = primary_action {
                let w = draw_pill_button(
                    &mut pm,
                    bx * s,
                    btn_y * s,
                    24.0 * s,
                    label,
                    11.0,
                    12.0,
                    PillBtnStyle::Primary,
                    snap.hovered == Some(AeroHit::ActionPrimary),
                    true,
                    s,
                ) / s;
                hits.push(HitTarget {
                    id: AeroHit::ActionPrimary,
                    rect: (bx, btn_y, w, 24.0),
                });
                bx += w + 6.0;
            }
            let tlabel = if *show_trace {
                "Trace: on"
            } else {
                "Trace: off"
            };
            let tw = draw_pill_button(
                &mut pm,
                bx * s,
                btn_y * s,
                24.0 * s,
                tlabel,
                10.5,
                10.0,
                PillBtnStyle::Soft,
                snap.hovered == Some(AeroHit::TraceToggle),
                true,
                s,
            ) / s;
            hits.push(HitTarget {
                id: AeroHit::TraceToggle,
                rect: (bx, btn_y, tw, 24.0),
            });
            bx += tw + 6.0;
            let clabel = if *copied { "Copied" } else { "Copy" };
            let cw = draw_pill_button(
                &mut pm,
                bx * s,
                btn_y * s,
                24.0 * s,
                clabel,
                10.5,
                10.0,
                PillBtnStyle::Ghost,
                snap.hovered == Some(AeroHit::Copy),
                true,
                s,
            ) / s;
            hits.push(HitTarget {
                id: AeroHit::Copy,
                rect: (bx, btn_y, cw, 24.0),
            });

            draw_rosette(
                &mut pm,
                orb_tone,
                cx,
                orb_cy,
                s,
                snap.phase,
                snap.orb_hovered,
                true,
            );
        }

        AeroView::Hold { hold } => {
            let tone_rgb = if hold.danger {
                Rgb(255, 112, 102)
            } else {
                Rgb(125, 211, 252)
            };
            // Island 1: compact top Holding pill.
            let bfont = Txt::bold(13.0 * s);
            let mfont = Txt::sans(13.0 * s);
            let lead = "Holding";
            let sub = " · Waiting for you";
            let lw = bfont.width(lead) / s;
            let sw = mfont.width(sub) / s;
            let pw = 14.0 + 6.5 + 9.0 + lw + sw + 12.0 + 22.0 + 7.0;
            let px = orb_cx_l - pw / 2.0;
            let mid_y = pill_y + (PILL_HEIGHT / 2.0) * s;
            draw_glass(
                &mut pm,
                px * s,
                pill_y,
                pw * s,
                PILL_HEIGHT * s,
                (PILL_HEIGHT / 2.0) * s,
                s,
                0.80,
                0.17,
                1.0,
                1.0,
            );
            live_dot(
                &mut pm,
                (px + 17.25) * s,
                mid_y,
                tone_rgb,
                s,
                snap.time_secs,
                true,
            );
            bfont.draw_center_y(
                &mut pm,
                lead,
                (px + 29.5) * s,
                mid_y,
                rgba(243, 246, 251, 0.98),
            );
            mfont.draw_center_y(
                &mut pm,
                sub,
                (px + 29.5 + lw) * s,
                mid_y,
                rgba(241, 245, 249, 0.62),
            );
            let stop_cx = px + pw - 7.0 - 11.0;
            stop_puck(
                &mut pm,
                stop_cx * s,
                mid_y,
                s,
                snap.hovered == Some(AeroHit::Stop),
            );
            hits.push(HitTarget {
                id: AeroHit::Stop,
                rect: (stop_cx - 12.0, pill_top_l + 4.0, 24.0, 28.0),
            });

            // Island 2: detached `22px` rounded Hold glass card.
            let card_y_l = pill_top_l + PILL_HEIGHT + 10.0;
            let card_x_l = orb_cx_l - CARD_WIDTH / 2.0;
            let mut card_h_l = 66.0 + 40.0;
            if !hold.detail.is_empty() {
                card_h_l += 36.0;
            }
            draw_glass(
                &mut pm,
                card_x_l * s,
                card_y_l * s,
                CARD_WIDTH * s,
                card_h_l * s,
                22.0 * s,
                s,
                0.84,
                0.15,
                1.05,
                1.0,
            );
            let pad_in = 16.0;
            draw_countdown_ring(
                &mut pm,
                (card_x_l + pad_in + 13.0) * s,
                (card_y_l + 30.0) * s,
                11.5 * s,
                s,
                hold.countdown_frac,
                &hold.countdown_label,
                tone_rgb,
            );
            let tx = card_x_l + pad_in + 36.0;
            let qfont = Txt::bold(13.5 * s);
            let sfont = Txt::sans(11.5 * s);
            let qfit = qfont.fit(&hold.question, (CARD_WIDTH - pad_in * 2.0 - 36.0) * s);
            let sfit = sfont.fit(&hold.subtitle, (CARD_WIDTH - pad_in * 2.0 - 36.0) * s);
            qfont.draw_center_y(
                &mut pm,
                &qfit,
                tx * s,
                (card_y_l + 23.0) * s,
                rgba(248, 250, 252, 0.99),
            );
            sfont.draw_center_y(
                &mut pm,
                &sfit,
                tx * s,
                (card_y_l + 40.0) * s,
                if hold.danger {
                    rgba(255, 138, 128, 0.90)
                } else {
                    rgba(226, 232, 240, 0.62)
                },
            );

            let mut row_y = card_y_l + 58.0;
            if !hold.detail.is_empty() {
                let dx = card_x_l + pad_in;
                let dw = CARD_WIDTH - pad_in * 2.0;
                if let Some(pill) = rounded_rect(dx * s, row_y * s, dw * s, 26.0 * s, 12.0 * s) {
                    pm.fill_path(
                        &pill,
                        &solid(rgba(0, 0, 0, 0.30)),
                        FillRule::Winding,
                        Transform::identity(),
                        None,
                    );
                    let st = Stroke {
                        width: 1.0 * s,
                        ..Stroke::default()
                    };
                    pm.stroke_path(
                        &pill,
                        &solid(rgba(255, 255, 255, 0.06)),
                        &st,
                        Transform::identity(),
                        None,
                    );
                }
                let mf = Txt::mono(10.8 * s);
                let df = mf.fit(&hold.detail, (dw - 20.0) * s);
                mf.draw_center_y(
                    &mut pm,
                    &df,
                    (dx + 10.0) * s,
                    (row_y + 13.0) * s,
                    rgba(186, 230, 253, 0.78),
                );
                row_y += 36.0;
            }

            let btn_h = 28.0;
            let aw = draw_pill_button(
                &mut pm,
                (card_x_l + pad_in) * s,
                row_y * s,
                btn_h * s,
                &hold.verb,
                12.0,
                14.0,
                if hold.danger {
                    PillBtnStyle::Danger
                } else {
                    PillBtnStyle::Primary
                },
                snap.hovered == Some(AeroHit::HoldApprove),
                hold.settled,
                s,
            ) / s;
            hits.push(HitTarget {
                id: AeroHit::HoldApprove,
                rect: (card_x_l + pad_in, row_y, aw, btn_h),
            });
            let ex = card_x_l + pad_in + aw + 7.0;
            let ew = draw_pill_button(
                &mut pm,
                ex * s,
                row_y * s,
                btn_h * s,
                "Edit first",
                12.0,
                14.0,
                PillBtnStyle::Soft,
                snap.hovered == Some(AeroHit::HoldEdit),
                true,
                s,
            ) / s;
            hits.push(HitTarget {
                id: AeroHit::HoldEdit,
                rect: (ex, row_y, ew, btn_h),
            });
            let cfont = Txt::bold(12.0 * s);
            let cw = 28.0 + cfont.width("Cancel") / s;
            let cancel_x = card_x_l + CARD_WIDTH - pad_in - cw;
            draw_pill_button(
                &mut pm,
                cancel_x * s,
                row_y * s,
                btn_h * s,
                "Cancel",
                12.0,
                14.0,
                PillBtnStyle::Ghost,
                snap.hovered == Some(AeroHit::HoldCancel),
                true,
                s,
            );
            hits.push(HitTarget {
                id: AeroHit::HoldCancel,
                rect: (cancel_x, row_y, cw, btn_h),
            });

            draw_rosette(
                &mut pm,
                Tone::Ice,
                cx,
                orb_cy,
                s,
                snap.phase,
                snap.orb_hovered,
                true,
            );
        }
    }

    Some(AeroFrame {
        pixmap: pm,
        width_l,
        height_l,
        anchor_x_l: orb_cx_l,
        orb_cy_l,
        hits,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_all_states_with_hits() {
        let views = vec![
            AeroView::Idle {
                reveal: 0.0,
                task: String::new(),
                live: true,
                focused: false,
                caret_on: false,
            },
            AeroView::Idle {
                reveal: 1.0,
                task: String::new(),
                live: true,
                focused: true,
                caret_on: true,
            },
            AeroView::Listening {
                transcribing: false,
                level: 0.7,
            },
            AeroView::Flying {
                waypoint: "Write the reply".into(),
            },
            AeroView::Expanded {
                title: "Writing reply".into(),
                meta: "Outlook".into(),
                beads: vec![
                    AeroBead {
                        text: "Outlook".into(),
                        kind: BeadKind::Done,
                    },
                    AeroBead {
                        text: "Marta's thread".into(),
                        kind: BeadKind::Done,
                    },
                    AeroBead {
                        text: "Write reply".into(),
                        kind: BeadKind::Now,
                    },
                ],
                whisper: "Typing: “Hi Marta, Friday works…”".into(),
                whisper_sub: None,
                telemetry: "15.2s · $0.0014".into(),
                show_trace: false,
                trace_lines: vec!["click e14 · Reply".into()],
                copied: false,
                primary_action: None,
                done_tone: false,
                error_tone: false,
                flying: true,
            },
            AeroView::Hold {
                hold: AeroHold {
                    question: "Send reply to Marta Nowak?".into(),
                    subtitle: "Outlook · attaches Q1 deck.pdf".into(),
                    detail: "WP 03 · click e21 · \"Send\"".into(),
                    verb: "Send".into(),
                    danger: false,
                    settled: true,
                    countdown_label: "4m".into(),
                    countdown_frac: 0.82,
                },
            },
            AeroView::Done {
                summary: "9 steps · 15.2s".into(),
            },
        ];
        for view in views {
            let f = render_aero(&AeroSnapshot {
                view,
                phase: 0.4,
                time_secs: 0.4,
                scale: 1.0,
                hovered: None,
                orb_hovered: false,
            })
            .expect("frame renders");
            assert!(f.pixmap.width() > 100 && f.pixmap.height() > 60);
            assert!(!f.hits.is_empty());
        }
    }

    #[test]
    #[ignore = "writes target/aero-*.png for visual inspection"]
    fn write_aero_samples() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
        let save = |name: &str, view: AeroView| {
            let f = render_aero(&AeroSnapshot {
                view,
                phase: 0.6,
                time_secs: 0.3,
                scale: 2.0,
                hovered: None,
                orb_hovered: false,
            })
            .expect("frame renders");
            let file = std::fs::File::create(dir.join(format!("aero-{name}.png"))).unwrap();
            let mut enc = png::Encoder::new(file, f.pixmap.width(), f.pixmap.height());
            enc.set_color(png::ColorType::Rgba);
            let mut w = enc.write_header().unwrap();
            let mut straight = f.pixmap.data().to_vec();
            for px in straight.as_chunks_mut::<4>().0 {
                let a = px[3] as f32 / 255.0;
                if a > 0.0 {
                    for c in &mut px[..3] {
                        *c = ((*c as f32 / a).min(255.0)).round() as u8;
                    }
                }
            }
            w.write_image_data(&straight).unwrap();
        };
        save(
            "idle",
            AeroView::Idle {
                reveal: 0.0,
                task: String::new(),
                live: true,
                focused: false,
                caret_on: false,
            },
        );
        save(
            "idle-hover",
            AeroView::Idle {
                reveal: 1.0,
                task: String::new(),
                live: true,
                focused: true,
                caret_on: true,
            },
        );
        save(
            "listening",
            AeroView::Listening {
                transcribing: false,
                level: 0.85,
            },
        );
        save(
            "flying",
            AeroView::Flying {
                waypoint: "Write the reply".into(),
            },
        );
        save(
            "expanded",
            AeroView::Expanded {
                title: "Writing reply".into(),
                meta: "Outlook".into(),
                beads: vec![
                    AeroBead {
                        text: "Outlook".into(),
                        kind: BeadKind::Done,
                    },
                    AeroBead {
                        text: "Marta's thread".into(),
                        kind: BeadKind::Done,
                    },
                    AeroBead {
                        text: "Write reply".into(),
                        kind: BeadKind::Now,
                    },
                ],
                whisper: "Typing: “Hi Marta, Friday works for me…”".into(),
                whisper_sub: None,
                telemetry: "15.2s · $0.0014".into(),
                show_trace: false,
                trace_lines: vec![
                    "click e14 · Reply".into(),
                    "type e9 \"Hi Marta, Friday works for me…\"".into(),
                ],
                copied: false,
                primary_action: None,
                done_tone: false,
                error_tone: false,
                flying: true,
            },
        );
        save(
            "hold",
            AeroView::Hold {
                hold: AeroHold {
                    question: "Send reply to Marta Nowak?".into(),
                    subtitle: "Outlook · attaches Q1 deck.pdf".into(),
                    detail: "WP 03 · click e21 · \"Send\" · sends something".into(),
                    verb: "Send".into(),
                    danger: false,
                    settled: true,
                    countdown_label: "4m".into(),
                    countdown_frac: 0.82,
                },
            },
        );
        save(
            "done",
            AeroView::Done {
                summary: "9 steps · 15.2s".into(),
            },
        );
    }
}
