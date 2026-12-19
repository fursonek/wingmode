//! `wingmode`: the command line. The desktop app arrives in M4.

mod cmd;
mod platform;
mod term;

use std::path::PathBuf;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "wingmode",
    version,
    about = "Wingmode: the open-source agent that flies your desktop."
)]
struct Cli {
    /// Log more (or set RUST_LOG).
    #[arg(long, short, global = true)]
    verbose: bool,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Check this machine: OS, DPI awareness, monitors, capture, input, model settings.
    Doctor,
    /// Capture one frame and save it as PNG.
    Shot {
        #[arg(long, default_value = "wingmode-shot.png")]
        out: PathBuf,
        /// Monitor id from `wingmode doctor` (default: primary).
        #[arg(long)]
        monitor: Option<u32>,
    },
    /// Print the accessibility tree of the foreground window, as the planner sees it.
    Snapshot {
        /// A window whose title contains this text, instead of the foreground window.
        #[arg(long)]
        window: Option<String>,
        /// Wait this many seconds first, to switch to another window.
        #[arg(long, default_value_t = 0.0)]
        after: f64,
        /// Give up after this many milliseconds.
        #[arg(long, default_value_t = 1500)]
        budget_ms: u64,
        /// Print JSON with bounds instead of the compact form.
        #[arg(long)]
        json: bool,
    },
    /// Measure capture and encode latency.
    Bench {
        #[command(subcommand)]
        what: cmd::bench::BenchCmd,
    },
    /// Inject input by hand, for testing.
    Input {
        /// Wait this many seconds first, to switch to another window.
        #[arg(long, default_value_t = 0.0)]
        after: f64,
        #[command(subcommand)]
        what: cmd::input::InputCmd,
    },
    /// Store, show or delete model API keys (kept in Windows Credential Manager).
    Key {
        #[command(subcommand)]
        what: cmd::key::KeyCmd,
    },
    /// Read the flight log: what Wingmode did, and who approved what.
    Log {
        #[command(subcommand)]
        what: cmd::log::LogCmd,
    },
    /// Local speech to text: install the Parakeet model, test it.
    Voice {
        #[command(subcommand)]
        what: cmd::voice::VoiceCmd,
    },
    /// Fly a task: look at the screen, ask the model, act. Dry run unless --live.
    Fly {
        /// What to do, in plain words, e.g. "Open Notepad and type hello"
        task: String,
        /// Actually move the mouse and press keys. Without it, Wingmode only shows the plan.
        #[arg(long)]
        live: bool,
        /// Stop after this many look-plan-act steps
        #[arg(long, default_value_t = 15)]
        max_steps: u32,
        /// Monitor index from `wingmode doctor` (default: the primary monitor)
        #[arg(long)]
        monitor: Option<u32>,
        /// Jump the pointer instead of gliding (benchmarks).
        #[arg(long)]
        instant: bool,
    },
}

fn main() -> std::process::ExitCode {
    let cli = Cli::parse();
    let filter = if cli.verbose {
        "wingmode=debug,info"
    } else {
        "warn"
    };
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(filter)),
        )
        .with_writer(std::io::stderr)
        .init();
    platform::init();

    let result = match cli.cmd {
        Cmd::Doctor => cmd::doctor::run(),
        Cmd::Shot { out, monitor } => cmd::shot::run(&out, monitor),
        Cmd::Bench { what } => cmd::bench::run(what),
        Cmd::Snapshot {
            window,
            after,
            budget_ms,
            json,
        } => cmd::snapshot::run(window, after, budget_ms, json),
        Cmd::Input { after, what } => cmd::input::run(after, what),
        Cmd::Key { what } => cmd::key::run(what),
        Cmd::Log { what } => cmd::log::run(what),
        Cmd::Voice { what } => cmd::voice::run(what),
        Cmd::Fly {
            task,
            live,
            max_steps,
            monitor,
            instant,
        } => cmd::fly::run(task, live, max_steps, monitor, instant),
    };
    match result {
        Ok(code) => code,
        Err(e) => {
            term::error(&format!("{e:#}"));
            std::process::ExitCode::FAILURE
        }
    }
}
