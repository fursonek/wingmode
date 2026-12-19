use std::process::ExitCode;
use std::time::Duration;

use clap::Subcommand;
use wingmode_core::{Injector, Motion, MouseButton, Point};

use crate::platform;
use crate::term::muted;

#[derive(Subcommand)]
pub enum InputCmd {
    /// Move the pointer to physical pixel x,y on the virtual desktop.
    Move {
        #[arg(allow_hyphen_values = true)]
        x: i32,
        #[arg(allow_hyphen_values = true)]
        y: i32,
        #[arg(long)]
        glide: Option<u32>,
    },
    /// Click where the pointer is.
    Click {
        #[arg(default_value = "left", value_parser = ["left", "right", "middle"])]
        button: String,
        #[arg(long)]
        double: bool,
    },
    /// Type text into the focused window.
    Type { text: String },
    /// Press a key or chord, e.g. ctrl+s, alt+tab, enter.
    Key { chord: String },
    /// Scroll the wheel; positive is up.
    Scroll {
        #[arg(allow_hyphen_values = true)]
        notches: i32,
    },
    /// Bring a window forward by part of its title.
    Focus { query: String },
}

pub fn run(after: f64, what: InputCmd) -> anyhow::Result<ExitCode> {
    if after > 0.0 {
        println!("{}", muted(&format!("acting in {after} s…")));
        std::thread::sleep(Duration::from_secs_f64(after));
    }
    let mut inj = platform::injector();
    match what {
        InputCmd::Move { x, y, glide } => {
            let motion = glide.map_or(Motion::Instant, |ms| Motion::Glide { ms });
            inj.pointer_move(Point::new(x, y), motion)?;
            #[cfg(windows)]
            if let Some(p) = wingmode_input::cursor_pos() {
                println!("pointer at {},{}", p.x, p.y);
            }
        }
        InputCmd::Click { button, double } => {
            let b = match button.as_str() {
                "right" => MouseButton::Right,
                "middle" => MouseButton::Middle,
                _ => MouseButton::Left,
            };
            inj.click(b, if double { 2 } else { 1 })?;
        }
        InputCmd::Type { text } => inj.type_text(&text)?,
        InputCmd::Key { chord } => {
            let c = wingmode_models::parse::parse_chord(&chord)
                .ok_or_else(|| anyhow::anyhow!("unknown key or chord `{chord}`"))?;
            inj.key(&c)?;
        }
        InputCmd::Scroll { notches } => inj.scroll(0, notches)?,
        InputCmd::Focus { query } => match inj.focus_window(&query)? {
            Some(title) => println!("focused \"{title}\""),
            None => anyhow::bail!("no visible window title contains \"{query}\""),
        },
    }
    Ok(ExitCode::SUCCESS)
}
