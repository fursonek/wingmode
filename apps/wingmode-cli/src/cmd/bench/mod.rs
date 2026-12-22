//! `wingmode bench`: how fast each stage is on this computer. Nothing here moves the mouse or
//! presses a key: the flights it times go to hands that only write down when they were asked.

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod engine;
mod report;

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use clap::Subcommand;
use wingmode_core::ScreenSource;

pub use self::report::Row;
use crate::platform;
use crate::term::{ice, muted, volt};

#[derive(Subcommand)]
pub enum BenchCmd {
    /// Everything below, one after the other, and a report if you name a folder for it.
    All {
        /// Write the report here, as Markdown and JSON, e.g. benchmarks
        #[arg(long)]
        out: Option<PathBuf>,
        /// Also time your model's first action. This costs a few requests.
        #[arg(long)]
        online: bool,
    },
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
    /// What Wingmode itself adds to a flight: from your request to the question leaving for
    /// the model, from the model's first line to the mouse, and a request that needs no model.
    Engine {
        #[arg(long, default_value_t = 20)]
        runs: u32,
        /// Also ask your model for real. This costs a few requests.
        #[arg(long)]
        online: bool,
    },
    /// The desktop app: start, memory and processor time while it waits.
    App {
        /// How long to watch it wait
        #[arg(long, default_value_t = 10)]
        secs: u64,
    },
    /// Speech to text on a WAV file (default: a sample shipped with the voice model).
    #[cfg(feature = "voice")]
    Voice {
        #[arg(long, default_value_t = 10)]
        runs: u32,
        #[arg(long)]
        wav: Option<PathBuf>,
    },
}

pub fn run(what: BenchCmd) -> anyhow::Result<ExitCode> {
    if cfg!(debug_assertions) {
        println!(
            "{}",
            muted("This is a debug build: the numbers mean little. Use a release build.")
        );
    }
    match what {
        BenchCmd::All { out, online } => all(out, online)?,
        BenchCmd::Capture { frames, monitor } => show("capture", &capture(frames, monitor)?),
        BenchCmd::Encode { runs, long_edge } => show("encode", &encode(runs, long_edge)?),
        BenchCmd::Snapshot { runs, window } => show("snapshot", &snapshot(runs, window)?),
        BenchCmd::Engine { runs, online } => show("engine", &engine(runs, online)?),
        BenchCmd::App { secs } => show("app", &app(secs)?),
        #[cfg(feature = "voice")]
        BenchCmd::Voice { runs, wav } => show("voice", &[super::voice::bench(runs, wav)?]),
    }
    Ok(ExitCode::SUCCESS)
}

fn show(name: &str, rows: &[Row]) {
    println!("{} {name}", volt("BENCH"));
    for r in rows {
        println!("{r}");
    }
}

fn all(out: Option<PathBuf>, online: bool) -> anyhow::Result<()> {
    anyhow::ensure!(
        out.is_none() || !cfg!(debug_assertions),
        "a report needs a release build: cargo run --release -p wingmode-cli -- bench all"
    );
    let mut rows = Vec::new();
    let mut part = |name: &str, r: anyhow::Result<Vec<Row>>| match r {
        Ok(r) => {
            show(name, &r);
            rows.extend(r);
        }
        // One part that cannot run here does not spoil the rest.
        Err(e) => println!("{} {name}  {e:#}", ice("SKIPPED")),
    };
    part("capture", capture(200, None));
    part(
        "encode",
        encode(100, 1280).and_then(|mut a| {
            a.extend(encode(100, 1456)?);
            Ok(a)
        }),
    );
    part("snapshot", snapshot(50, None));
    part("engine", engine(20, online));
    #[cfg(feature = "voice")]
    part("voice", super::voice::bench(10, None).map(|r| vec![r]));
    part("app", app(10));
    part("size", Ok(sizes()));
    if let Some(dir) = out {
        for f in report::write(&dir, &rows)? {
            println!("{} {}", volt("WROTE"), f.display());
        }
    }
    Ok(())
}

/// How big the two programs are.
fn sizes() -> Vec<Row> {
    let Ok(me) = std::env::current_exe() else {
        return Vec::new();
    };
    let command_line = if cfg!(feature = "voice") {
        ("Command line, with speech", 25.0)
    } else {
        ("Command line", 10.0)
    };
    [
        (command_line, me.clone()),
        (("Desktop app", 25.0), me.with_file_name("wingmode-app.exe")),
    ]
    .into_iter()
    .filter_map(|((name, target), path)| {
        let mb = std::fs::metadata(path).ok()?.len() as f64 / 1e6;
        Some(Row::one(name, "MB", mb).target(target))
    })
    .collect()
}

#[cfg(windows)]
fn engine(runs: u32, online: bool) -> anyhow::Result<Vec<Row>> {
    engine::bench(runs, online)
}

#[cfg(windows)]
fn app(secs: u64) -> anyhow::Result<Vec<Row>> {
    app::bench(secs)
}

#[cfg(windows)]
fn snapshot(runs: u32, window: Option<String>) -> anyhow::Result<Vec<Row>> {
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
    let mut samples = Vec::with_capacity(runs as usize);
    for _ in 0..runs {
        let t = Instant::now();
        take()?;
        samples.push(ms(t.elapsed()));
    }
    let note = format!(
        "{}, {} controls",
        wingmode_core::app_name(&first.app),
        first.elements.len()
    );
    Ok(vec![
        Row::of("Controls of the front window", samples)
            .target(40.0)
            .note(note),
    ])
}

#[cfg(windows)]
fn capture(frames: u32, monitor: Option<u32>) -> anyhow::Result<Vec<Row>> {
    let mut cap = match monitor {
        Some(id) => wingmode_capture::DxgiCapture::monitor(wingmode_core::MonitorId(id))?,
        None => wingmode_capture::DxgiCapture::primary()?,
    };
    let first = cap.latest()?;
    let size = format!("{}x{}", first.width, first.height);
    let mut live = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    while (live.len() as u32) < frames && Instant::now() < deadline {
        if cap.next_frame(Duration::from_millis(50))?.is_some()
            && let Some(c) = cap.last_frame_cost()
        {
            live.push(ms(c));
        }
    }
    let mut rows = Vec::new();
    // Fewer say nothing: the screen was still.
    if live.len() >= 10 {
        rows.push(
            Row::of("Screen change to memory", live)
                .target(4.0)
                .note(size.clone()),
        );
    }
    let mut readback = Vec::with_capacity(frames as usize);
    for _ in 0..frames {
        readback.push(ms(cap.bench_readback()?));
    }
    rows.push(
        Row::of("Whole screen, graphics card to memory", readback)
            .target(4.0)
            .note(size),
    );
    Ok(rows)
}

#[cfg(not(windows))]
fn capture(_: u32, _: Option<u32>) -> anyhow::Result<Vec<Row>> {
    anyhow::bail!("runs on Windows for now")
}

#[cfg(not(windows))]
fn snapshot(_: u32, _: Option<String>) -> anyhow::Result<Vec<Row>> {
    anyhow::bail!("runs on Windows for now")
}

#[cfg(not(windows))]
fn engine(_: u32, _: bool) -> anyhow::Result<Vec<Row>> {
    anyhow::bail!("runs on Windows for now")
}

#[cfg(not(windows))]
fn app(_: u64) -> anyhow::Result<Vec<Row>> {
    anyhow::bail!("runs on Windows for now")
}

fn encode(runs: u32, long_edge: u32) -> anyhow::Result<Vec<Row>> {
    let frame = platform::screen(None)?.latest()?;
    let mut samples = Vec::with_capacity(runs as usize);
    let mut bytes = 0;
    for _ in 0..runs {
        let t = Instant::now();
        let img = wingmode_vision::encode_for_model(&frame, long_edge, 70)?;
        samples.push(ms(t.elapsed()));
        bytes = img.jpeg.len();
    }
    let note = format!("from {}x{}, {} KB", frame.width, frame.height, bytes / 1024);
    Ok(vec![
        Row::of(&format!("Picture for the model, {long_edge} px"), samples)
            .target(6.0)
            .note(note),
    ])
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}
