//! `wingmode voice`: the speech models, and a test of them.

#[cfg(feature = "voice")]
mod listen;

use std::io::Write;
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use clap::Subcommand;
use wingmode_voice::model;

#[cfg(feature = "voice")]
pub use self::listen::bench;
use crate::term::{ice, muted, volt};

#[derive(Subcommand)]
pub enum VoiceCmd {
    /// Is the voice model installed, and where.
    Status,
    /// Download the local speech to text model (the one the settings pick).
    Install,
    /// Delete the downloaded voice model.
    Remove,
    /// Transcribe a WAV file, or speak into the microphone for a few seconds.
    #[cfg(feature = "voice")]
    Test {
        /// A 16-bit PCM WAV file. Default: a sample shipped with the model.
        #[arg(long)]
        wav: Option<std::path::PathBuf>,
        /// Record this many seconds from the microphone instead.
        #[arg(long)]
        secs: Option<f64>,
    },
}

pub fn run(what: VoiceCmd) -> anyhow::Result<ExitCode> {
    match what {
        VoiceCmd::Status => {
            let active = model::active();
            let words = if active.name == model::BANGLA_STT.name {
                "Bangla + English model"
            } else {
                "model"
            };
            match model::installed() {
                Some(d) => println!("  {}  {}", volt("installed"), d.display()),
                None => println!(
                    "  {}  run {} to download the {} ({} MB)",
                    muted("not installed"),
                    ice("wingmode voice install"),
                    words,
                    active.bytes / 1_000_000
                ),
            }
            Ok(ExitCode::SUCCESS)
        }
        VoiceCmd::Install => install(),
        VoiceCmd::Remove => {
            model::uninstall()?;
            println!("  Voice model removed.");
            Ok(ExitCode::SUCCESS)
        }
        #[cfg(feature = "voice")]
        VoiceCmd::Test { wav, secs } => listen::test(wav, secs),
    }
}

fn install() -> anyhow::Result<ExitCode> {
    let active = model::active();
    if let Some(d) = model::installed() {
        println!("  Already installed in {}", d.display());
        return Ok(ExitCode::SUCCESS);
    }
    println!("  Downloading {}", muted(active.url));
    let t0 = Instant::now();
    let mut last = Instant::now() - Duration::from_secs(1);
    let cancel = AtomicBool::new(false);
    let dir = model::install(
        |done, total| {
            if last.elapsed() >= Duration::from_millis(250) || done == total {
                last = Instant::now();
                let mb = |b: u64| b as f64 / 1_048_576.0;
                print!(
                    "\r  {:>5.1}%  {:>6.1} / {:.1} MB",
                    done as f64 * 100.0 / total.max(1) as f64,
                    mb(done),
                    mb(total)
                );
                let _ = std::io::stdout().flush();
            }
        },
        &cancel,
    )?;
    println!(
        "\n  {}  {} in {:.0} s",
        volt("installed"),
        dir.display(),
        t0.elapsed().as_secs_f64()
    );
    Ok(ExitCode::SUCCESS)
}
