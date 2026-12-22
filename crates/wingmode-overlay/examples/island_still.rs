//! The Island asking about a dangerous step, as one transparent picture for the README.
//!
//! `cargo run -p wingmode-overlay --example island_still -- hold.png`

use wingmode_overlay::island::{IslandSnapshot, Motion};
use wingmode_overlay::{IslandView, render_island};

const SCALE: f32 = 3.2;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let out = std::env::args().nth(1).ok_or("name a file to write to")?;
    let view = IslandView::Hold {
        kicker: "Needs your OK".into(),
        meta: "Presses Shift+Delete · File Explorer".into(),
        question: "Delete these 12 files from Invoices?".into(),
        lit: None,
        verb: "Delete for good".into(),
        danger: true,
        settled: true,
        reply: String::new(),
        listening: false,
        level: 0.0,
        hint: "Enter to approve · Esc to skip".into(),
        countdown: 0.72,
        speaking: false,
    };
    // Two seconds of motion, so that everything has arrived.
    let mut motion = Motion::default();
    motion.observe(0.0, None, &view, false);
    for i in 0..120 {
        motion.tick(f64::from(i) / 60.0, &view, false, true);
    }
    let anim = motion.anim(&view, false);
    let frame = render_island(&IslandSnapshot {
        view: &view,
        ghost: motion.ghost_alpha(),
        anim: &anim,
        scale: SCALE,
        time: 2.0,
        hovered: None,
        animate: false,
    })
    .ok_or("no picture")?;
    let pm = &frame.pixmap;
    let file = std::io::BufWriter::new(std::fs::File::create(&out)?);
    let mut enc = png::Encoder::new(file, pm.width(), pm.height());
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?
        .write_image_data(&wingmode_overlay::mark::to_rgba(pm))?;
    println!("{out}: {} x {}", pm.width(), pm.height());
    Ok(())
}
