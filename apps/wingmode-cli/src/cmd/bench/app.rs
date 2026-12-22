//! The desktop app while it waits: how fast it is there, and what it costs to have around.

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::Context;

use super::ms;
use super::report::Row;

const STARTS: usize = 5;
/// The mark on the Island breathes a few times after a start and then holds still. Waiting is
/// what comes after that.
const COMES_TO_REST: Duration = Duration::from_secs(18);

/// Ends the app when the bench is over, or fails.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Starts the app waiting for its shortcut, but beside the person's work: no focus, no
/// shortcut, no tray. Returns once it says that it is ready.
fn start(exe: &Path) -> anyhow::Result<(Running, Duration)> {
    let t = Instant::now();
    let mut child = Command::new(exe)
        .args(["--demo", "idle"])
        .env("WINGMODE_SAY_READY", "1")
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let out = child.stdout.take();
    let app = Running(child);
    let mut line = String::new();
    BufReader::new(out.context("the app has no output")?).read_line(&mut line)?;
    anyhow::ensure!(line.trim() == "ready", "the app did not start");
    Ok((app, t.elapsed()))
}

pub fn bench(secs: u64) -> anyhow::Result<Vec<Row>> {
    let exe = std::env::current_exe()?.with_file_name("wingmode-app.exe");
    anyhow::ensure!(exe.exists(), "there is no wingmode-app.exe next to me");
    let mut starts = Vec::new();
    for _ in 1..STARTS {
        starts.push(ms(start(&exe)?.1));
    }
    let (app, took) = start(&exe)?;
    starts.push(ms(took));
    let mut rows = vec![Row::of("Start of the app", starts).target(200.0)];

    std::thread::sleep(COMES_TO_REST);
    let cost = || wingmode_capture::process_cost(app.0.id()).context("reading the app's cost");
    let (before, t) = (cost()?, Instant::now());
    std::thread::sleep(Duration::from_secs(secs.max(1)));
    let after = cost()?;
    let cpu = after.cpu.saturating_sub(before.cpu).as_secs_f64() / t.elapsed().as_secs_f64();
    rows.push(Row::one("Processor while it waits", "% of a core", cpu * 100.0).target(0.5));
    rows.push(
        Row::one(
            "Memory while it waits",
            "MB",
            after.private_bytes as f64 / 1e6,
        )
        .target(60.0)
        .note("private bytes, no voice model loaded"),
    );
    Ok(rows)
}
