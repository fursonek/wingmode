//! Text to speech with Supertone's Supertonic 3 through sherpa-onnx: one model for 31
//! languages, read straight from the text (no phonemizer), faster than real time on a CPU.

use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};

use sherpa_onnx::{
    GenerationConfig, OfflineTts, OfflineTtsConfig, OfflineTtsModelConfig,
    OfflineTtsSupertonicModelConfig,
};

use crate::{Result, err};

/// Sound to play, and how long it took to make.
#[derive(Debug, Clone, Default)]
pub struct Speech {
    pub samples: Vec<f32>,
    pub rate: u32,
    pub took: Duration,
}

impl Speech {
    pub fn length(&self) -> Duration {
        Duration::from_secs_f64(self.samples.len() as f64 / f64::from(self.rate.max(1)))
    }
}

/// How the voice sounds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Style {
    /// Which of the built-in speakers.
    pub speaker: i32,
    /// 1.0 is the model's own pace; larger is faster.
    pub speed: f32,
    /// Refinement steps: more is cleaner and slower.
    pub steps: i32,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            speaker: 6,
            speed: 1.1,
            steps: 6,
        }
    }
}

/// A loaded voice. Loading takes about a second; keep it around.
pub struct Voice {
    tts: OfflineTts,
}

impl Voice {
    /// Load the model from its folder (see [`crate::model::VOICE`]).
    pub fn load(dir: &Path) -> Result<Self> {
        let file = |f: &str| Some(dir.join(f).to_string_lossy().into_owned());
        let config = OfflineTtsConfig {
            model: OfflineTtsModelConfig {
                supertonic: OfflineTtsSupertonicModelConfig {
                    duration_predictor: file("duration_predictor.int8.onnx"),
                    text_encoder: file("text_encoder.int8.onnx"),
                    vector_estimator: file("vector_estimator.int8.onnx"),
                    vocoder: file("vocoder.int8.onnx"),
                    tts_json: file("tts.json"),
                    unicode_indexer: file("unicode_indexer.bin"),
                    voice_style: file("voice.bin"),
                },
                num_threads: crate::stt::threads(),
                provider: Some("cpu".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        let tts = OfflineTts::create(&config).ok_or_else(|| {
            err(format!(
                "The voice in {} could not be loaded.",
                dir.display()
            ))
        })?;
        Ok(Self { tts })
    }

    pub fn speakers(&self) -> i32 {
        self.tts.num_speakers()
    }

    /// Say `text` in `lang` (`"en"`, `"pl"`, …).
    pub fn say(&self, text: &str, lang: &str, style: Style) -> Speech {
        let t0 = Instant::now();
        let text = text.trim();
        if text.is_empty() {
            return Speech::default();
        }
        let mut extra = HashMap::new();
        extra.insert("lang".to_string(), serde_json::json!(lang));
        let config = GenerationConfig {
            sid: style.speaker,
            num_steps: style.steps,
            speed: style.speed,
            extra: Some(extra),
            ..Default::default()
        };
        let Some(audio) =
            self.tts
                .generate_with_config(text, &config, None::<fn(&[f32], f32) -> bool>)
        else {
            return Speech::default();
        };
        Speech {
            samples: audio.samples().to_vec(),
            rate: audio.sample_rate().max(1) as u32,
            took: t0.elapsed(),
        }
    }
}

/// Sentences, so the first can play while the next is being made.
pub fn sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = text.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        cur.push(c);
        let end = matches!(c, '.' | '!' | '?' | '…' | '\n')
            && chars.get(i + 1).is_none_or(|n| n.is_whitespace());
        if end {
            let s = cur.trim();
            if !s.is_empty() {
                out.push(s.to_string());
            }
            cur.clear();
        }
    }
    let s = cur.trim();
    if !s.is_empty() {
        out.push(s.to_string());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_splits_into_sentences() {
        assert_eq!(
            sentences("Saved it. The file is zakupy.txt!\nDone"),
            vec!["Saved it.", "The file is zakupy.txt!", "Done"]
        );
        assert_eq!(sentences("  "), Vec::<String>::new());
    }

    /// Writes sample WAVs and prints timings: `cargo test -p wingmode-voice --release
    /// voice_samples -- --ignored --nocapture` (needs the voice downloaded).
    #[test]
    #[ignore]
    fn voice_samples() {
        let dir = crate::model::pack_installed(&crate::model::VOICE).expect("voice installed");
        let t0 = Instant::now();
        let voice = Voice::load(&dir).unwrap();
        println!("load {:?}, {} speakers", t0.elapsed(), voice.speakers());
        let out = std::env::var("WINGMODE_SAMPLES").unwrap_or_else(|_| ".".into());
        let lines = [
            (
                "en",
                "Done. Your shopping list is on the desktop as zakupy dot txt.",
            ),
            (
                "pl",
                "Gotowe. Lista zakupów jest na pulpicie jako plik zakupy.",
            ),
            ("en", "Should I send this reply to Marta?"),
            ("pl", "Czy mam wysłać tę odpowiedź do Marty?"),
        ];
        for sid in [0, 3, 6, 8] {
            for (i, (lang, text)) in lines.iter().enumerate() {
                let s = voice.say(
                    text,
                    lang,
                    Style {
                        speaker: sid,
                        ..Style::default()
                    },
                );
                println!(
                    "sid {sid} {lang}: {:?} for {:?} of speech",
                    s.took,
                    s.length()
                );
                let path = format!("{out}/s{sid}-{i}-{lang}.wav");
                write_wav(&path, &s.samples, s.rate);
            }
        }
    }

    fn write_wav(path: &str, samples: &[f32], rate: u32) {
        let data: Vec<u8> = samples
            .iter()
            .flat_map(|s| ((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes())
            .collect();
        let mut w = Vec::with_capacity(44 + data.len());
        w.extend_from_slice(b"RIFF");
        w.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        w.extend_from_slice(b"WAVEfmt ");
        w.extend_from_slice(&16u32.to_le_bytes());
        w.extend_from_slice(&1u16.to_le_bytes());
        w.extend_from_slice(&1u16.to_le_bytes());
        w.extend_from_slice(&rate.to_le_bytes());
        w.extend_from_slice(&(rate * 2).to_le_bytes());
        w.extend_from_slice(&2u16.to_le_bytes());
        w.extend_from_slice(&16u16.to_le_bytes());
        w.extend_from_slice(b"data");
        w.extend_from_slice(&(data.len() as u32).to_le_bytes());
        w.extend_from_slice(&data);
        std::fs::write(path, w).unwrap();
    }
}
