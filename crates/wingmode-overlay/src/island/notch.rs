//! Optional notch: the Island tucks into the top of the screen until the pointer comes near.

use super::IslandView;

/// How much of the resting mark stays visible when tucked, in logical pixels.
pub const LIP: f32 = 10.0;
/// How close the pointer must come to the top, in logical pixels, to call the Island out.
pub const REACH_Y: f32 = 56.0;
/// How far from the Island's centre the pointer may be, in logical pixels.
pub const REACH_X: f32 = 160.0;

/// A critically-underdamped spring, the same kind the Island uses for its size.
#[derive(Clone, Copy, Debug, Default)]
pub struct Tuck {
    pub x: f32,
    v: f32,
}

impl Tuck {
    pub fn step(&mut self, target: f32, dt: f32, animate: bool) {
        if !animate {
            self.x = target;
            self.v = 0.0;
            return;
        }
        let n = ((dt / 0.004).ceil() as usize).clamp(1, 12);
        let h = dt / n as f32;
        for _ in 0..n {
            let a = 260.0 * (target - self.x) - 21.0 * self.v;
            self.v += a * h;
            self.x += self.v * h;
        }
        if (target - self.x).abs() < 0.05 && self.v.abs() < 0.5 {
            self.x = target;
            self.v = 0.0;
        }
    }

    pub fn settled(&self, target: f32) -> bool {
        self.x == target && self.v == 0.0
    }
}

/// Whether this view may tuck away. Work, questions and answers stay on screen.
pub fn may_tuck(view: &IslandView) -> bool {
    matches!(view, IslandView::Idle | IslandView::Hint { .. })
}

/// 1 when the Island should tuck, 0 when it should be fully out.
pub fn tuck_target(notch: bool, view: &IslandView, hover: bool, focused: bool) -> f32 {
    if notch && may_tuck(view) && !hover && !focused {
        1.0
    } else {
        0.0
    }
}

/// True when the pointer is in the strip that calls a tucked Island out.
pub fn near(px: i32, py: i32, anchor_x: i32, monitor_top: i32, scale: f32) -> bool {
    let s = scale.max(0.5);
    let dy = (py - monitor_top) as f32 / s;
    let dx = ((px - anchor_x) as f32 / s).abs();
    (-8.0..=REACH_Y).contains(&dy) && dx <= REACH_X
}

/// How far to lift the window, in physical pixels.
pub fn lift(tuck: f32, from_top: f32, island_h: f32, scale: f32) -> i32 {
    let hidden = (from_top + island_h - LIP).max(0.0);
    (tuck.clamp(0.0, 1.0) * hidden * scale.max(0.5)).round() as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_tucks_only_when_the_option_is_on_and_nobody_is_near() {
        assert_eq!(tuck_target(false, &IslandView::Idle, false, false), 0.0);
        assert_eq!(tuck_target(true, &IslandView::Idle, false, false), 1.0);
        assert_eq!(tuck_target(true, &IslandView::Idle, true, false), 0.0);
        assert_eq!(tuck_target(true, &IslandView::Idle, false, true), 0.0);
        assert_eq!(
            tuck_target(
                true,
                &IslandView::Hint {
                    keys: "Ctrl+Space".into()
                },
                false,
                false
            ),
            1.0
        );
    }

    #[test]
    fn work_and_questions_stay_out() {
        let listen = IslandView::Listen {
            said: String::new(),
            tentative: 0,
            label: crate::island::ListenLabel::Listening,
            level: 0.0,
        };
        assert!(!may_tuck(&listen));
        assert_eq!(tuck_target(true, &listen, false, false), 0.0);
    }

    #[test]
    fn the_pointer_calls_it_out_from_the_top_strip() {
        assert!(near(960, 8, 960, 0, 1.0));
        assert!(near(960, 40, 960, 0, 1.0));
        assert!(!near(960, 80, 960, 0, 1.0));
        assert!(!near(700, 8, 960, 0, 1.0));
        assert!(near(960, 108, 960, 100, 1.0));
    }

    #[test]
    fn a_full_tuck_leaves_only_the_lip() {
        assert_eq!(lift(0.0, 47.0, 40.0, 1.0), 0);
        assert_eq!(lift(1.0, 47.0, 40.0, 1.0), 77);
        assert_eq!(lift(1.0, 47.0, 40.0, 1.25), 96);
    }

    #[test]
    fn reduced_motion_snaps_the_tuck() {
        let mut t = Tuck::default();
        t.step(1.0, 0.016, false);
        assert!(t.settled(1.0));
        t.step(0.0, 0.016, true);
        assert!(!t.settled(0.0));
    }
}
