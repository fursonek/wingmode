//! The Island's part of the README animation: its real drawing and motion, played from a
//! script, one transparent picture per frame. `brand/tools/film.py` draws the desktop around
//! it.
//!
//! `cargo run -p wingmode-overlay --example island_film -- <folder>`

use std::fmt::Write as _;
use std::path::PathBuf;

use wingmode_overlay::island::{IslandSnapshot, Motion};
use wingmode_overlay::{FlySteps, IslandHit, IslandView, ListenLabel, ResultTone, render_island};

/// Seconds between two frames; a GIF counts in hundredths.
const FRAME: f64 = 0.03;
/// The loop: it ends as it starts, on the resting mark.
const LENGTH: f64 = 11.4;
const SCALE: f32 = 1.6;

/// When each word is heard.
const WORDS: [(f64, &str); 5] = [
    (0.42, "Send"),
    (0.62, "Ana"),
    (0.80, "the"),
    (0.94, "March"),
    (1.14, "report"),
];

fn fly(step: &str, count: &str, actions: u32, progress: f32) -> IslandView {
    IslandView::Fly {
        step: step.into(),
        count: count.into(),
        actions,
        progress,
        caption: None,
        steps: FlySteps::default(),
        passthrough: true,
        speaking: false,
    }
}

/// What the Island shows at `t`, and what the pointer rests on.
fn script(t: f64) -> (IslandView, Option<IslandHit>) {
    let view = if !(0.15..10.7).contains(&t) {
        IslandView::Idle
    } else if t < 1.95 {
        let heard: Vec<&str> = WORDS.iter().filter(|w| w.0 <= t).map(|w| w.1).collect();
        let talking = t < 1.4;
        let voice = (t * 21.0).sin() * (t * 7.3).sin();
        IslandView::Listen {
            tentative: usize::from(talking && !heard.is_empty()),
            said: heard.join(" "),
            label: if talking {
                ListenLabel::Listening
            } else {
                ListenLabel::Planning
            },
            level: if talking {
                0.45 + 0.4 * voice.abs() as f32
            } else {
                0.0
            },
        }
    } else if t < 3.05 {
        fly("Finding the report", "1 · 1s", u32::from(t >= 3.0), 0.18)
    } else if t < 6.2 {
        let actions = 1 + [3.95, 4.45, 5.0, 5.4].iter().filter(|a| **a <= t).count() as u32;
        let count = if t < 4.4 { "2 · 2s" } else { "3 · 3s" };
        fly(
            "Writing to Ana",
            count,
            actions,
            0.3 + 0.08 * actions as f32,
        )
    } else if t < 7.85 {
        IslandView::Hold {
            kicker: "Needs your OK".into(),
            meta: "Clicks “Send” · Outlook".into(),
            question: "Send this email to Ana?".into(),
            lit: None,
            verb: "Send".into(),
            danger: false,
            settled: t >= 6.6,
            reply: String::new(),
            listening: false,
            level: 0.0,
            hint: "Enter to approve · Esc to skip".into(),
            countdown: (1.0 - (t - 6.2) / 9.0) as f32,
            speaking: true,
        }
    } else if t < 8.75 {
        fly("Sending", "4 · 7s", 6 + u32::from(t >= 8.1), 0.9)
    } else {
        IslandView::Result {
            tone: ResultTone::Ok,
            lead: "Done".into(),
            meta: "4 steps".into(),
            message: "Ana has the March report.".into(),
            lit: None,
            primary: None,
            show_trace: false,
            trace: Vec::new(),
            copied: false,
            follow: None,
            speaking: false,
        }
    };
    let on = (7.45..7.85).contains(&t).then_some(IslandHit::Approve);
    (view, on)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let out = PathBuf::from(std::env::args().nth(1).ok_or("name a folder to write to")?);
    std::fs::create_dir_all(&out)?;
    let mut motion = Motion::default();
    let mut before: Option<IslandView> = None;
    let mut list = String::new();
    // A second at rest first, so that the first frame is the last one's next.
    let lead_in = (1.0 / FRAME) as i64;
    let frames = (LENGTH / FRAME).round() as i64;
    for i in -lead_in..frames {
        let t = i as f64 * FRAME;
        let clock = t + 1.0;
        let (view, hovered) = script(t);
        if before.as_ref() != Some(&view) {
            motion.observe(clock, before.as_ref(), &view, false);
        }
        motion.tick(clock, &view, false, true);
        if i >= 0 {
            let anim = motion.anim(&view, false);
            let frame = render_island(&IslandSnapshot {
                view: &view,
                ghost: motion.ghost_alpha(),
                anim: &anim,
                scale: SCALE,
                time: clock as f32,
                hovered,
                animate: true,
            })
            .ok_or("no picture")?;
            let file = std::fs::File::create(out.join(format!("{i:04}.png")))?;
            let pm = &frame.pixmap;
            let mut enc = png::Encoder::new(std::io::BufWriter::new(file), pm.width(), pm.height());
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.set_compression(png::Compression::Fast);
            enc.write_header()?
                .write_image_data(&wingmode_overlay::mark::to_rgba(pm))?;
            // Frame, the island's size, and where its "yes" button is, in picture pixels.
            let yes = frame.hits.iter().find(|h| h.id == IslandHit::Approve);
            let (x, y, w, h) = yes.map_or((0.0, 0.0, 0.0, 0.0), |h| h.rect);
            let px = |v: f32| v * SCALE;
            writeln!(
                list,
                "{i} {} {} {} {} {} {}",
                px(anim.w),
                px(anim.h),
                px(x),
                px(y),
                px(w),
                px(h)
            )?;
        }
        before = Some(view);
    }
    std::fs::write(out.join("frames.txt"), list)?;
    println!("{frames} frames in {}", out.display());
    Ok(())
}
