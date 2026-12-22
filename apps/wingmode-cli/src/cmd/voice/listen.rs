//! Trying out and timing speech to text. Needs the speech library (the `voice` feature).

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use wingmode_voice::{Parakeet, Recorder, model, stt};

use crate::cmd::bench::Row;
use crate::term::{ice, muted};

fn load() -> anyhow::Result<Parakeet> {
    let Some(dir) = model::installed() else {
        bail!("The voice model is not installed. Run `wingmode voice install` first.");
    };
    let t0 = Instant::now();
    let p = Parakeet::load(&dir)?;
    println!(
        "  {}",
        muted(&format!("model loaded in {} ms", t0.elapsed().as_millis()))
    );
    Ok(p)
}

pub fn test(wav: Option<PathBuf>, secs: Option<f64>) -> anyhow::Result<ExitCode> {
    let parakeet = load()?;
    let (rate, samples) = if let Some(secs) = secs {
        let rec = Recorder::start()?;
        println!("  Recording {secs:.0} s from {}. Speak now.", rec.device);
        let end = Instant::now() + Duration::from_secs_f64(secs.clamp(0.5, 60.0));
        while Instant::now() < end {
            std::thread::sleep(Duration::from_millis(80));
            let bars = (rec.level() * 30.0) as usize;
            print!("\r  {:<30}", "|".repeat(bars));
            let _ = std::io::stdout().flush();
        }
        println!();
        let r = rec.stop();
        (r.rate, r.samples)
    } else {
        let path = match wav {
            Some(p) => p,
            None => model::sample_wav().context("No sample WAV in the model folder; pass --wav")?,
        };
        println!("  {}", muted(&path.display().to_string()));
        stt::read_wav(&path)?
    };
    // Where end-of-speech detection would have stopped listening (with a second of silence
    // after the recording, as if the person had stopped talking).
    let mut ep = wingmode_voice::endpoint::Endpoint::new();
    let block = (rate as usize / 100).max(1);
    let padded = samples
        .iter()
        .copied()
        .chain(std::iter::repeat_n(0.0, rate as usize * 2));
    let padded: Vec<f32> = padded.collect();
    let mut ended = None;
    for (i, chunk) in padded.chunks(block).enumerate() {
        let rms = (chunk.iter().map(|s| s * s).sum::<f32>() / chunk.len() as f32).sqrt();
        if ep.feed(rms, 10.0) != wingmode_voice::endpoint::State::Listening {
            ended = Some((i + 1) as f64 / 100.0);
            break;
        }
    }
    let t = parakeet.transcribe(rate, &samples);
    println!(
        "  {}",
        ice(if t.text.is_empty() {
            "(nothing heard)"
        } else {
            &t.text
        })
    );
    println!(
        "  {}",
        muted(&format!(
            "{:.1} s of audio in {} ms ({:.0}x real time)",
            t.audio.as_secs_f64(),
            t.took.as_millis(),
            t.audio.as_secs_f64() / t.took.as_secs_f64().max(1e-6)
        ))
    );
    if let Some(at) = ended {
        println!(
            "  {}",
            muted(&format!(
                "end of speech detected at {at:.2} s (audio ends at {:.2} s)",
                t.audio.as_secs_f64()
            ))
        );
    }
    Ok(ExitCode::SUCCESS)
}

/// `wingmode bench voice`: recognition latency on a WAV file.
pub fn bench(runs: u32, wav: Option<PathBuf>) -> anyhow::Result<Row> {
    let parakeet = load()?;
    let path = match wav {
        Some(p) => p,
        None => model::sample_wav().context("No sample WAV in the model folder; pass --wav")?,
    };
    let (rate, samples) = stt::read_wav(&path)?;
    parakeet.transcribe(rate, &samples); // warm up
    let ms: Vec<f64> = (0..runs.max(1))
        .map(|_| parakeet.transcribe(rate, &samples).took.as_secs_f64() * 1000.0)
        .collect();
    let audio = samples.len() as f64 / f64::from(rate.max(1));
    Ok(Row::of("End of speech to words", ms)
        .target(250.0)
        .note(format!("{audio:.1} s of speech, Parakeet TDT 0.6B v3")))
}
