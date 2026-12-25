//! Time and colour in motion, and what "reduced motion" does to them.

use std::sync::atomic::{AtomicBool, Ordering};

use egui::{Color32, Ui};

static REDUCED: AtomicBool = AtomicBool::new(false);

/// Reduced motion: no easing, no breathing badge, no pings. Follows the app's own setting, or
/// Windows' "Animation effects" switch when that says so.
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
