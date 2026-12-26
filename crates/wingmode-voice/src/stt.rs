//! Speech to text with NVIDIA Parakeet TDT 0.6B v3 and AI4Bharat IndicConformer (Bengali)
//! through sherpa-onnx.

use std::path::Path;
use std::time::{Duration, Instant};

use sherpa_onnx::{
    OfflineNemoEncDecCtcModelConfig, OfflineRecognizer, OfflineRecognizerConfig,
    OfflineTransducerModelConfig,
};

use crate::resample::{RATE, to_16k};
use crate::{Result, err};
use wingmode_config::Settings;

/// The speech engine the settings picked: Parakeet, or IndicConformer (Bangla + English).
pub enum Engine {
    Parakeet(Parakeet),
    Bangla(BanglaStt),
}

impl Engine {
    /// Load the engine for `model` (`parakeet`, `bangla`, or `omni`) from its directory.
    pub fn load(dir: &Path, model: &str) -> Result<Self> {
        match model.trim().to_ascii_lowercase().as_str() {
            "bangla" | "omni" => Ok(Self::Bangla(BanglaStt::load(dir)?)),
            _ => Ok(Self::Parakeet(Parakeet::load(dir)?)),
        }
    }

    /// The engine for the saved settings, if its model is installed.
    pub fn active() -> Result<Self> {
        let dir = crate::model::installed().ok_or_else(|| err("No voice model installed."))?;
        let s = Settings::load();
        Self::load(&dir, &s.voice_model)
    }

    /// Recognize mono audio at any sample rate (it is resampled to 16 kHz).
    pub fn transcribe(&self, rate: u32, samples: &[f32]) -> Transcript {
        let s = Settings::load();
        self.transcribe_with(rate, samples, s.prefer_bangla)
    }

    /// Recognize mono audio with optional Bengali script normalization.
    pub fn transcribe_with(&self, rate: u32, samples: &[f32], prefer_bangla: bool) -> Transcript {
        match self {
            Self::Parakeet(p) => p.transcribe(rate, samples),
            Self::Bangla(b) => b.transcribe_with(rate, samples, prefer_bangla),
        }
    }
}

/// A loaded AI4Bharat IndicConformer Bengali CTC recognizer (188.5 MiB int8 NeMo CTC).
pub struct BanglaStt {
    rec: OfflineRecognizer,
}

impl BanglaStt {
    /// Load the model from its folder (see [`crate::model::BANGLA_STT`]).
    pub fn load(dir: &Path) -> Result<Self> {
        let file = |f: &str| Some(dir.join(f).to_string_lossy().into_owned());
        let mut config = OfflineRecognizerConfig::default();
        config.model_config.nemo_ctc = OfflineNemoEncDecCtcModelConfig {
            model: file("model.int8.onnx"),
        };
        config.model_config.tokens = file("tokens.txt");
        config.model_config.num_threads = threads();
        config.model_config.provider = Some("cpu".into());
        config.decoding_method = Some("greedy_search".into());
        let rec = OfflineRecognizer::create(&config).ok_or_else(|| {
            err(format!(
                "The Bangla voice model in {} could not be loaded.",
                dir.display()
            ))
        })?;
        Ok(Self { rec })
    }

    /// Recognize mono audio at any sample rate (it is resampled to 16 kHz).
    pub fn transcribe(&self, rate: u32, samples: &[f32]) -> Transcript {
        self.transcribe_with(rate, samples, true)
    }

    /// Recognize mono audio with optional Bengali script preference.
    pub fn transcribe_with(&self, rate: u32, samples: &[f32], prefer_bangla: bool) -> Transcript {
        let audio = Duration::from_secs_f64(samples.len() as f64 / f64::from(rate.max(1)));
        let t0 = Instant::now();
        if rate == 0 || samples.is_empty() || audio < Duration::from_millis(250) {
            return Transcript {
                text: String::new(),
                audio,
                took: t0.elapsed(),
            };
        }
        // Modest leading and trailing silence helps CTC finish edge syllables in mixed speech.
        let mut audio_in = vec![0.0f32; RATE as usize / 5];
        audio_in.extend_from_slice(&to_16k(rate, samples));
        audio_in.resize(audio_in.len() + RATE as usize * 9 / 20, 0.0);
        let stream = self.rec.create_stream();
        stream.accept_waveform(RATE as i32, &audio_in);
        self.rec.decode(&stream);
        let text = stream
            .get_result()
            .map(|r| {
                let clean = tidy(&r.text);
                if prefer_bangla {
                    fix_hybrid_bn_latin(&normalize_bangla(&clean))
                } else {
                    clean
                }
            })
            .unwrap_or_default();
        Transcript {
            text,
            audio,
            took: t0.elapsed(),
        }
    }
}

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
    /// Load the model from its folder (see [`crate::model::PARAKEET`]).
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
        let mut audio_in = to_16k(rate, samples).into_owned();
        audio_in.resize(audio_in.len() + RATE as usize * 3 / 10, 0.0);
        let stream = self.rec.create_stream();
        stream.accept_waveform(RATE as i32, &audio_in);
        self.rec.decode(&stream);
        let text = stream
            .get_result()
            .map(|r| normalize_bangla(&tidy(&r.text)))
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

pub(crate) fn threads() -> i32 {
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

/// Repairs stray ASCII letters that Omnilingual CTC occasionally mixes into a single
/// Bengali word (e.g. `কmপলিট` -> `কমপলিট`, `কmপলeট` -> `কমপলেট`). Pure Bengali and pure
/// Latin/English words (plus URLs/paths/emails) are left untouched.
fn fix_hybrid_bn_latin(text: &str) -> String {
    text.split_whitespace()
        .map(|tok| {
            if tok.contains("://") || tok.contains('@') || tok.contains('\\') || tok.contains('/') {
                return tok.to_string();
            }
            let has_bn = tok.chars().any(|c| {
                ('\u{0985}'..='\u{09B9}').contains(&c) || ('\u{09DC}'..='\u{09DF}').contains(&c)
            });
            let has_latin = tok.chars().any(|c| c.is_ascii_alphabetic());
            if !(has_bn && has_latin) {
                return tok.to_string();
            }
            let chars: Vec<char> = tok.chars().collect();
            let mut out = String::with_capacity(tok.len() * 2);
            let mut i = 0;
            let mut prev_consonant = false;
            let is_bn_cons = |c: char| {
                ('\u{0995}'..='\u{09B9}').contains(&c) || ('\u{09DC}'..='\u{09DF}').contains(&c)
            };
            while i < chars.len() {
                let c = chars[i];
                if !c.is_ascii_alphabetic() {
                    out.push(c);
                    prev_consonant = is_bn_cons(c);
                    i += 1;
                    continue;
                }
                let lo = c.to_ascii_lowercase();
                let next = chars.get(i + 1).map(char::to_ascii_lowercase);
                let pair = match (lo, next) {
                    ('c', Some('h')) => Some(("চ", true)),
                    ('s', Some('h')) => Some(("শ", true)),
                    ('t', Some('h')) => Some(("থ", true)),
                    ('p', Some('h')) => Some(("ফ", true)),
                    ('k', Some('h')) => Some(("খ", true)),
                    ('g', Some('h')) => Some(("ঘ", true)),
                    ('b', Some('h')) => Some(("ভ", true)),
                    ('d', Some('h')) => Some(("ধ", true)),
                    ('n', Some('g')) => Some(("ং", false)),
                    ('e', Some('e')) | ('e', Some('a')) => {
                        Some((if prev_consonant { "ী" } else { "ঈ" }, false))
                    }
                    ('o', Some('o')) => Some((if prev_consonant { "ু" } else { "উ" }, false)),
                    ('o', Some('u')) => Some((if prev_consonant { "ৌ" } else { "ঔ" }, false)),
                    ('a', Some('i')) => Some((if prev_consonant { "াই" } else { "আই" }, false)),
                    _ => None,
                };
                if let Some((rep, cons)) = pair {
                    out.push_str(rep);
                    prev_consonant = cons;
                    i += 2;
                    continue;
                }
                let (rep, cons) = match lo {
                    'a' => (if prev_consonant { "া" } else { "আ" }, false),
                    'e' => (if prev_consonant { "ে" } else { "এ" }, false),
                    'i' => (if prev_consonant { "ি" } else { "ই" }, false),
                    'o' => (if prev_consonant { "ো" } else { "ও" }, false),
                    'u' => (if prev_consonant { "ু" } else { "উ" }, false),
                    'b' => ("ব", true),
                    'c' | 'k' | 'q' => ("ক", true),
                    'd' => ("ড", true),
                    'f' => ("ফ", true),
                    'g' => ("গ", true),
                    'h' => ("হ", true),
                    'j' | 'z' => ("জ", true),
                    'l' => ("ল", true),
                    'm' => ("ম", true),
                    'n' => ("ন", true),
                    'p' => ("প", true),
                    'r' => ("র", true),
                    's' => ("স", true),
                    't' => ("ট", true),
                    'v' => ("ভ", true),
                    'w' => ("ও", false),
                    'x' => ("ক্স", true),
                    'y' => ("য়", true),
                    _ => ("", false),
                };
                out.push_str(rep);
                prev_consonant = cons;
                i += 1;
            }
            out
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Map Devanagari, Gujarati and Assamese letters emitted by the multilingual CTC head back
/// to their Bengali equivalents. Latin/ASCII text and punctuation are left untouched.
fn normalize_bangla(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        let code = c as u32;
        // Fold Gujarati into the Devanagari block offset before mapping to Bengali.
        let d = if (0x0A81..=0x0AEF).contains(&code) {
            code - 0x0180
        } else {
            code
        };
        let mapped = match d {
            0x0901..=0x0903 | 0x0905..=0x090C | 0x0910 | 0x0914..=0x0928 | 0x092A..=0x0930 => {
                char::from_u32(d + 0x0080)
            }
            0x090D | 0x0911 => Some('অ'),
            0x090E | 0x090F => Some('এ'),
            0x0912 | 0x0913 => Some('ও'),
            0x0929 => Some('ন'),
            0x0931 => Some('র'),
            0x0932..=0x0934 => Some('ল'),
            0x0935 => Some('ব'),
            0x0936..=0x0939 => char::from_u32(d + 0x0080),
            0x093C..=0x0944 => char::from_u32(d + 0x0080),
            0x0945..=0x0947 => Some('ে'),
            0x0948 => Some('ৈ'),
            0x0949..=0x094B => Some('ো'),
            0x094C => Some('ৌ'),
            0x094D => Some('্'),
            0x0958 => Some('ক'),
            0x0959 => Some('খ'),
            0x095A => Some('গ'),
            0x095B => Some('জ'),
            0x095C => Some('ড়'),
            0x095D => Some('ঢ়'),
            0x095E => Some('ফ'),
            0x095F => Some('য়'),
            0x0966..=0x096F => char::from_u32(d + 0x0080),
            // Assamese ra/wa.
            0x09F0 => Some('র'),
            0x09F1 => Some('ব'),
            _ => None,
        };
        out.push(mapped.unwrap_or(c));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tidy_collapses_spaces() {
        assert_eq!(tidy("  Otwórz   notatnik \n"), "Otwórz notatnik");
    }

    #[test]
    fn fix_hybrid_bn_latin_repairs_mixed_tokens_only() {
        assert_eq!(fix_hybrid_bn_latin("কmপলিট"), "কমপলিট");
        assert_eq!(fix_hybrid_bn_latin("কmপলeট"), "কমপলেট");
        assert_eq!(fix_hybrid_bn_latin("hেল্প"), "হেল্প");
        assert_eq!(fix_hybrid_bn_latin("ফাইl"), "ফাইল");
        assert_eq!(
            fix_hybrid_bn_latin("open complete Chrome https://example.com/ফাইল"),
            "open complete Chrome https://example.com/ফাইল"
        );
        assert_eq!(
            fix_hybrid_bn_latin("আমার কmপলিট কাজ done"),
            "আমার কমপলিট কাজ done"
        );
    }

    #[test]
    fn normalize_bangla_folds_hindi_gujarati_and_assamese_scripts() {
        assert_eq!(normalize_bangla("आमार बारिर काज"), "আমার বারির কাজ");
        assert_eq!(normalize_bangla("तमार देश"), "তমার দেশ");
        assert_eq!(normalize_bangla("તમાર દેશ"), "তমার দেশ");
        assert_eq!(normalize_bangla("ফাইল ৰূপ ৱ"), "ফাইল রূপ ব");
        assert_eq!(normalize_bangla("१२३"), "১২৩");
        assert_eq!(
            normalize_bangla("open notepad करो 123"),
            "open notepad করো 123"
        );
    }

    #[test]
    #[ignore]
    fn bangla_stt_sample() {
        let dir = std::env::var_os("WINGMODE_BN_STT_DIR")
            .map(std::path::PathBuf::from)
            .or_else(|| crate::model::pack_installed(&crate::model::BANGLA_STT))
            .expect("bangla stt installed");
        let t0 = Instant::now();
        let b = BanglaStt::load(&dir).expect("load bangla stt");
        println!("load {:?}", t0.elapsed());
        for key in ["WINGMODE_OMNI_EN", "WINGMODE_OMNI_BN0", "WINGMODE_OMNI_BN1"] {
            if let Ok(path) = std::env::var(key) {
                let (rate, samples) = read_wav(Path::new(&path)).expect("read wav");
                let tr = b.transcribe(rate, &samples);
                println!(
                    "{key}: {:?} in {:?} ({:.2}s)",
                    tr.text,
                    tr.took,
                    tr.audio.as_secs_f64()
                );
                assert!(!tr.text.is_empty(), "{key} produced empty transcript");
            }
        }
    }
}
