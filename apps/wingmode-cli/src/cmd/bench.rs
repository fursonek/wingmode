use std::process::ExitCode;
use std::time::{Duration, Instant};

use clap::Subcommand;
use wingmode_core::ScreenSource;

use crate::platform;
use crate::term::{muted, percentiles, volt};

#[derive(Subcommand)]
pub enum BenchCmd {
    /// Frame acquire to BGRA in memory. Move a window or play a video meanwhile: a still
    /// screen produces no frames, and then the GPU-to-memory readback is measured instead.
    Capture {
        #[arg(long, default_value_t = 200)]
        frames: u32,
        #[arg(long)]
        monitor: Option<u32>,
    },
    /// Accessibility snapshots of a window (default: the foreground one).
    Snapshot {
        #[arg(long, default_value_t = 50)]
        runs: u32,
        /// A window whose title contains this text.
        #[arg(long)]
        window: Option<String>,
    },
    /// Downscale and JPEG-encode the current frame for the model.
    Encode {
        #[arg(long, default_value_t = 100)]
        runs: u32,
        #[arg(long, default_value_t = 1280)]
        long_edge: u32,
    },
    /// Speech to text on a WAV file (default: a sample shipped with the voice model).
    Voice {
        #[arg(long, default_value_t = 10)]
        runs: u32,
        #[arg(long)]
        wav: Option<std::path::PathBuf>,
    },
}

fn report(name: &str, samples: &mut [f64], target_p50: f64) {
    let (p50, p95) = percentiles(samples);
    let verdict = if p50 <= target_p50 {
        volt("within target")
    } else {
        "over target".into()
    };
    println!(
        "  {name:<28} p50 {p50:>6.2} ms   p95 {p95:>6.2} ms   n={:<4} {}  {verdict}",
        samples.len(),
        muted(&format!("target p50 ≤ {target_p50} ms"))
    );
}

pub fn run(what: BenchCmd) -> anyhow::Result<ExitCode> {
    match what {
        BenchCmd::Capture { frames, monitor } => capture(frames, monitor),
        BenchCmd::Encode { runs, long_edge } => encode(runs, long_edge),
        BenchCmd::Snapshot { runs, window } => snapshot(runs, window),
        BenchCmd::Voice { runs, wav } => super::voice::bench(runs, wav),
    }
}

#[cfg(windows)]
fn snapshot(runs: u32, window: Option<String>) -> anyhow::Result<ExitCode> {
    use wingmode_core::UiTree;
    let mut tree = wingmode_a11y::UiaTree::new()?;
    let budget = Duration::from_millis(2000);
    let hwnd = match &window {
        Some(q) => Some(
            wingmode_a11y::find_window(q)
                .ok_or_else(|| anyhow::anyhow!("no visible window title contains \"{q}\""))?,
        ),
        None => None,
    };
    let mut take = || match &hwnd {
        Some((h, _)) => tree.snapshot_window(*h, budget),
        None => tree.snapshot(budget),
    };
    let first = take()?;
    println!(
        "{} snapshot · \"{}\" · {} elements",
        volt("BENCH"),
        first.title,
        first.elements.len()
    );
    let mut samples = Vec::with_capacity(runs as usize);
    for _ in 0..runs {
        let t = Instant::now();
        take()?;
        samples.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    report("accessibility snapshot", &mut samples, 60.0);
    Ok(ExitCode::SUCCESS)
}

#[cfg(not(windows))]
fn snapshot(_: u32, _: Option<String>) -> anyhow::Result<ExitCode> {
    anyhow::bail!("accessibility snapshots run on Windows for now")
}

#[cfg(windows)]
fn capture(frames: u32, monitor: Option<u32>) -> anyhow::Result<ExitCode> {
    let mut cap = match monitor {
        Some(id) => wingmode_capture::DxgiCapture::monitor(wingmode_core::MonitorId(id))?,
        None => wingmode_capture::DxgiCapture::primary()?,
    };
    let first = cap.latest()?;
    println!(
        "{} capture · {}x{} {}",
        volt("BENCH"),
        first.width,
        first.height,
        first.monitor.name
    );

    let mut live = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    while (live.len() as u32) < frames && Instant::now() < deadline {
        if cap.next_frame(Duration::from_millis(50))?.is_some()
            && let Some(c) = cap.last_frame_cost()
        {
            live.push(c.as_secs_f64() * 1e3);
        }
    }
    if live.len() >= 10 {
        report("acquire → memory (live)", &mut live, 4.0);
    } else {
        println!(
            "  {}",
            muted("the screen was still: only a few live frames arrived")
        );
    }
    let mut readback = Vec::with_capacity(frames as usize);
    for _ in 0..frames {
        readback.push(cap.bench_readback()?.as_secs_f64() * 1e3);
    }
    report("GPU → memory readback", &mut readback, 4.0);
    Ok(ExitCode::SUCCESS)
}

#[cfg(not(windows))]
fn capture(_: u32, _: Option<u32>) -> anyhow::Result<ExitCode> {
    anyhow::bail!("capture benchmarks run on Windows for now")
}

fn encode(runs: u32, long_edge: u32) -> anyhow::Result<ExitCode> {
    let frame = platform::screen(None)?.latest()?;
    println!(
        "{} encode · {}x{} → {long_edge} px JPEG q70",
        volt("BENCH"),
        frame.width,
        frame.height
    );
    let mut samples = Vec::with_capacity(runs as usize);
    let mut bytes = 0;
    for _ in 0..runs {
        let t = Instant::now();
        let img = wingmode_vision::encode_for_model(&frame, long_edge, 70)?;
        samples.push(t.elapsed().as_secs_f64() * 1e3);
        bytes = img.jpeg.len();
    }
    report("downscale + JPEG", &mut samples, 6.0);
    println!("  {}", muted(&format!("{} KB per frame", bytes / 1024)));
    Ok(ExitCode::SUCCESS)
}
