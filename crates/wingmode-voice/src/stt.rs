//! Speech to text with NVIDIA Parakeet TDT 0.6B v3 through sherpa-onnx.

use std::path::Path;
use std::time::{Duration, Instant};

use sherpa_onnx::{OfflineRecognizer, OfflineRecognizerConfig, OfflineTransducerModelConfig};

use crate::{Result, err};

/// What was said.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Transcript {
    pub text: String,
    /// Length of the audio.
    pub audio: Duration,
    /// Time spent recognizing it.
    pub took: Duration,
}

/// A loaded recognizer. Loading takes a second or two; keep it around.
pub struct Parakeet {
    rec: OfflineRecognizer,
}

impl Parakeet {
    /// Load the model from its folder (see [`crate::model::installed`]).
    pub fn load(dir: &Path) -> Result<Self> {
        let file = |f: &str| Some(dir.join(f).to_string_lossy().into_owned());
        let mut config = OfflineRecognizerConfig::default();
        config.model_config.transducer = OfflineTransducerModelConfig {
            encoder: file("encoder.int8.onnx"),
            decoder: file("decoder.int8.onnx"),
            joiner: file("joiner.int8.onnx"),
        };
        config.model_config.tokens = file("tokens.txt");
        config.model_config.model_type = Some("nemo_transducer".into());
        config.model_config.num_threads = threads();
        config.model_config.provider = Some("cpu".into());
        config.decoding_method = Some("greedy_search".into());
        let rec = OfflineRecognizer::create(&config).ok_or_else(|| {
            err(format!(
                "The voice model in {} could not be loaded.",
                dir.display()
            ))
        })?;
        Ok(Self { rec })
    }

    /// Recognize mono audio at any sample rate (it is resampled to 16 kHz).
    pub fn transcribe(&self, rate: u32, samples: &[f32]) -> Transcript {
        let audio = Duration::from_secs_f64(samples.len() as f64 / f64::from(rate.max(1)));
        let t0 = Instant::now();
        // Too short to hold a word (or invalid rate): a click, not speech.
        if rate == 0 || samples.is_empty() || audio < Duration::from_millis(250) {
            return Transcript {
                text: String::new(),
                audio,
                took: t0.elapsed(),
            };
        }
        // A short silent tail lets the decoder finish the last word. An offline stream takes
        // its audio in one call: a second accept_waveform aborts the process.
        let mut audio_in = Vec::with_capacity(samples.len() + rate as usize / 3);
        audio_in.extend_from_slice(samples);
        audio_in.resize(samples.len() + rate as usize * 3 / 10, 0.0);
        let stream = self.rec.create_stream();
        stream.accept_waveform(rate as i32, &audio_in);
        self.rec.decode(&stream);
        let text = stream
            .get_result()
            .map(|r| tidy(&r.text))
            .unwrap_or_default();
        Transcript {
            text,
            audio,
            took: t0.elapsed(),
        }
    }
}

/// Read a WAV file as mono f32: (rate, samples).
pub fn read_wav(path: &Path) -> Result<(u32, Vec<f32>)> {
    let wave = sherpa_onnx::Wave::read(&path.to_string_lossy()).ok_or_else(|| {
        err(format!(
            "Could not read {} (16-bit PCM WAV expected).",
            path.display()
        ))
    })?;
    Ok((wave.sample_rate().max(0) as u32, wave.samples().to_vec()))
}

fn threads() -> i32 {
    let n = std::thread::available_parallelism().map_or(4, |n| n.get());
    (n / 2).clamp(1, 8) as i32
}

/// Collapse runs of whitespace, drop control/hidden format chars, and trim.
fn tidy(s: &str) -> String {
    s.chars()
        .filter(|&c| {
            c.is_whitespace() || (!c.is_control() && !wingmode_core::is_hidden_format_char(c))
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tidy_collapses_spaces() {
        assert_eq!(tidy("  Otwórz   notatnik \n"), "Otwórz notatnik");
    }
}
