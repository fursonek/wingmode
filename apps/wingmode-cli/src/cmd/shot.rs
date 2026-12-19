use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

use anyhow::Context;
use wingmode_core::ScreenSource;

use crate::platform;
use crate::term::muted;

pub fn run(out: &Path, monitor: Option<u32>) -> anyhow::Result<ExitCode> {
    let mut screen = platform::screen(monitor)?;
    let t = Instant::now();
    let frame = screen.latest()?;
    let capture = t.elapsed();
    let t = Instant::now();
    let png = wingmode_vision::encode_png(&frame)?;
    let encode = t.elapsed();
    std::fs::write(out, png).with_context(|| format!("writing {}", out.display()))?;
    println!(
        "{}  {}x{}  {}",
        out.display(),
        frame.width,
        frame.height,
        muted(&format!(
            "capture {:.1} ms · png {:.1} ms",
            capture.as_secs_f64() * 1e3,
            encode.as_secs_f64() * 1e3
        ))
    );
    Ok(ExitCode::SUCCESS)
}
