//! The mark, wherever the island is.

use std::f32::consts::{FRAC_PI_2, TAU};

use tiny_skia::{PathBuilder, Pixmap};
use wingmode_theme::Rgb;

use super::canvas::{Cv, arc_path, ease_out};
use super::pieces::check_path;
use super::{
    FollowUp, HitTarget, IslandHit, IslandSnapshot, IslandView, ListenLabel, OK, REST_BREATH,
    ResultTone, WHITE,
};

/// The mark: a volt cursor in a ring. It breathes at rest, meters your voice, runs a live
/// progress ring while working, taps when an action lands and draws a check when done.
pub(super) fn draw(
    pm: &mut Pixmap,
    s: f32,
    snap: &IslandSnapshot,
    (cx, cy): (f32, f32),
    c: Rgb,
    hits: &mut Vec<HitTarget>,
) {
    let a = snap.anim;
    let time = if snap.animate { snap.time } else { 0.0 };
    let mut cv = Cv {
        pm,
        s,
        ox: 0.0,
        oy: 0.0,
        alpha: 1.0,
        clip: None,
    };
    let view = snap.view;
    let flying = matches!(view, IslandView::Fly { .. });
    let holding = matches!(view, IslandView::Hold { .. });
    let listening = matches!(view, IslandView::Listen { .. });
    let thinking = matches!(
        view,
        IslandView::Listen {
            label: ListenLabel::Planning | ListenLabel::Writing,
            ..
        }
    );
    let speaking = match view {
        IslandView::Fly { speaking, .. }
        | IslandView::Hold { speaking, .. }
        | IslandView::Result { speaking, .. } => *speaking,
        _ => false,
    };
    let mic = matches!(
        view,
        IslandView::Hold {
            listening: true,
            ..
        }
    ) || matches!(
        view,
        IslandView::Result {
            follow: Some(FollowUp {
                listening: true,
                ..
            }),
            ..
        }
    );
    let ok_done = matches!(
        view,
        IslandView::Result {
            tone: ResultTone::Ok,
            ..
        }
    );

    // Breathing halo.
    let period = if flying { 1.4 } else { REST_BREATH };
    let br = 0.85 + 0.15 * (time * TAU / period).cos();
    cv.glow(cx, cy, 9.0 * br + 2.0, c, 0.42 * (0.7 + 0.3 * br));

    // Voice meter ring.
    if listening || mic || speaking {
        let rr = 14.0 * (0.82 + a.level * 0.5);
        cv.ring(cx, cy, rr, c, (0.35 + a.level).min(1.0), 1.5);
    }

    // In a finished card the mark keeps its size, so the words next to it do not drift off.
    if matches!(view, IslandView::Result { .. }) {
        cv.ring(cx, cy, 13.1, c, 0.3, 1.8);
    }

    // Progress ring with a comet running round it.
    if flying || holding || thinking {
        let rr = 13.1;
        if flying || holding {
            cv.ring(cx, cy, rr, WHITE, 0.13, 1.8);
            let p = a.progress.clamp(0.0, 1.0);
            if p > 0.005
                && let Some(arc) = arc_path(cx, cy, rr, -FRAC_PI_2, -FRAC_PI_2 + p * TAU)
            {
                cv.stroke(&arc, c, 1.0, 1.8);
            }
        }
        if flying || thinking {
            let speed = if thinking { 0.8 } else { 1.15 };
            let head = -FRAC_PI_2 + (time / speed).fract() * TAU;
            let n = 14;
            for i in 0..n {
                let t0 = i as f32 / n as f32;
                let t1 = (i + 1) as f32 / n as f32;
                let a0 = head - TAU * 0.36 * (1.0 - t0);
                let a1 = head - TAU * 0.36 * (1.0 - t1);
                if let Some(seg) = arc_path(cx, cy, rr, a0, a1 + 0.01) {
                    let k = t1 * t1;
                    let sc = if i == n - 1 { WHITE } else { c };
                    cv.stroke(&seg, sc, k * 0.95, 1.9);
                }
            }
        }
    }

    // A ripple and a little press when an action lands.
    let mut press = 1.0;
    if let Some(age) = a.tap_age
        && age < 0.45
    {
        let t = age / 0.45;
        cv.ring(
            cx,
            cy,
            15.0 * (0.7 + 0.65 * ease_out(t)),
            c,
            0.9 * (1.0 - t),
            1.5,
        );
        press = 1.0 - 0.3 * (t * std::f32::consts::PI).sin();
    }

    if listening {
        // A tiny live waveform replaces the cursor while you talk.
        let bars = 4;
        let total = bars as f32 * 2.5 + (bars - 1) as f32 * 2.0;
        for j in 0..bars {
            let jf = j as f32;
            let n = ((time * (6.0 + (j % 3) as f32) + jf * 1.9).sin()
                * (time * 3.7 + jf * 0.7).cos())
            .abs();
            let lvl = if thinking {
                0.25 + 0.2 * (time * 5.0 + jf).sin().abs()
            } else {
                a.level
            };
            let v = (0.2 + 0.8 * (lvl * (0.35 + 0.75 * n)).min(1.0)).clamp(0.2, 1.0);
            let bh = 14.0 * v;
            cv.rrect(
                cx - total / 2.0 + jf * 4.5,
                cy - bh / 2.0,
                2.5,
                bh,
                1.25,
                c,
                1.0,
            );
        }
    } else if ok_done {
        let t = ((a.result_age - 0.2) / 0.6).clamp(0.0, 1.0);
        if let Some(p) = check_path(cx, cy, 1.05, ease_out(t)) {
            cv.stroke(&p, OK, 1.0, 2.6);
        }
    } else {
        let k = 14.0 / 22.0 * if flying { 0.82 * press } else { press };
        // The cursor's visual centre sits at (9.8, 11.7) in its 22 × 24 box.
        let (ox, oy) = (cx - 9.8 * k, cy - 11.7 * k);
        let pts = [
            (3.0, 2.0),
            (3.0, 19.0),
            (7.6, 14.8),
            (10.6, 21.4),
            (13.4, 20.2),
            (10.5, 13.8),
            (16.6, 13.6),
        ];
        let mut pb = PathBuilder::new();
        for (i, (px, py)) in pts.iter().enumerate() {
            let (x, y) = (ox + px * k, oy + py * k);
            if i == 0 {
                pb.move_to(x, y);
            } else {
                pb.line_to(x, y);
            }
        }
        pb.close();
        if let Some(p) = pb.finish() {
            cv.fill(&p, c, 1.0);
        }
    }
    hits.push(HitTarget {
        id: IslandHit::Glyph,
        rect: (cx - 17.0, cy - 17.0, 34.0, 34.0),
    });
}
