//! Text to speech through sherpa-onnx: Supertone's Supertonic 3 (31 languages, no phonemizer).
//! Bengali speech runs via `crate::indic_tts` (Indic Tiny TTS Bengali, CC-BY-4.0).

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

/// Fold decomposed Bengali characters and expand digits into Bengali words.
pub(crate) fn normalize_bangla(text: &str) -> String {
    let mut folded_text = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let folded = match (c, chars.peek()) {
            ('\u{09A1}', Some('\u{09BC}')) => Some('\u{09DC}'), // ড + ় -> ড়
            ('\u{09A2}', Some('\u{09BC}')) => Some('\u{09DD}'), // ঢ + ় -> ঢ়
            ('\u{09AF}', Some('\u{09BC}')) => Some('\u{09DF}'), // য + ় -> য়
            ('\u{09C7}', Some('\u{09BE}')) => Some('\u{09CB}'), // ে + া -> ো
            ('\u{09C7}', Some('\u{09D7}')) => Some('\u{09CC}'), // ে + ৗ -> ৌ
            _ => None,
        };
        if let Some(ch) = folded {
            chars.next();
            folded_text.push(ch);
        } else {
            folded_text.push(c);
        }
    }
    expand_bangla_digits(&folded_text)
}

fn bn_digit(c: char) -> Option<u8> {
    match c {
        '0'..='9' => Some(c as u8 - b'0'),
        '০'..='৯' => Some((c as u32 - '০' as u32) as u8),
        _ => None,
    }
}

fn expand_bangla_digits(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let symbol = match c {
            '%' => Some("শতাংশ"),
            '$' => Some("ডলার"),
            '৳' => Some("টাকা"),
            _ => None,
        };
        if let Some(word) = symbol {
            if !out.is_empty() && !out.ends_with(|ch: char| ch.is_whitespace()) {
                out.push(' ');
            }
            out.push_str(word);
            if chars
                .peek()
                .is_some_and(|ch| !ch.is_whitespace() && !matches!(ch, '.' | ',' | '!' | '?' | '।'))
            {
                out.push(' ');
            }
            continue;
        }
        let Some(first) = bn_digit(c) else {
            out.push(c);
            continue;
        };
        let mut digits = vec![first];
        while let Some(&next) = chars.peek() {
            if let Some(d) = bn_digit(next) {
                digits.push(d);
                chars.next();
            } else {
                break;
            }
        }
        if !out.is_empty() && !out.ends_with(|ch: char| ch.is_whitespace()) {
            out.push(' ');
        }
        out.push_str(&bangla_number_words(&digits));
        // Read decimal fractions digit by digit when '.' sits between two numbers.
        if chars.peek() == Some(&'.') {
            let mut look = chars.clone();
            look.next();
            if look.peek().is_some_and(|&ch| bn_digit(ch).is_some()) {
                chars.next();
                out.push_str(" দশমিক");
                while let Some(&next) = chars.peek() {
                    if let Some(d) = bn_digit(next) {
                        chars.next();
                        out.push(' ');
                        out.push_str(&bangla_number_words(&[d]));
                    } else {
                        break;
                    }
                }
            }
        }
        if chars
            .peek()
            .is_some_and(|ch| !ch.is_whitespace() && !matches!(ch, '.' | ',' | '!' | '?' | '।'))
        {
            out.push(' ');
        }
    }
    out
}

fn bangla_number_words(digits: &[u8]) -> String {
    const WORDS: [&str; 101] = [
        "শূন্য",
        "এক",
        "দুই",
        "তিন",
        "চার",
        "পাঁচ",
        "ছয়",
        "সাত",
        "আট",
        "নয়",
        "দশ",
        "এগারো",
        "বারো",
        "তেরো",
        "চৌদ্দ",
        "পনেরো",
        "ষোলো",
        "সতেরো",
        "আঠারো",
        "উনিশ",
        "বিশ",
        "একুশ",
        "বাইশ",
        "তেইশ",
        "চব্বিশ",
        "পঁচিশ",
        "ছাব্বিশ",
        "সাতাশ",
        "আটাশ",
        "ঊনত্রিশ",
        "ত্রিশ",
        "একত্রিশ",
        "বত্রিশ",
        "তেত্রিশ",
        "চৌত্রিশ",
        "পঁয়ত্রিশ",
        "ছত্রিশ",
        "সাঁইত্রিশ",
        "আটত্রিশ",
        "ঊনচল্লিশ",
        "চল্লিশ",
        "একচল্লিশ",
        "বিয়াল্লিশ",
        "তেতাল্লিশ",
        "চুয়াল্লিশ",
        "পঁয়তাল্লিশ",
        "ছেচল্লিশ",
        "সাতচল্লিশ",
        "আটচল্লিশ",
        "ঊনপঞ্চাশ",
        "পঞ্চাশ",
        "একান্ন",
        "বায়ান্ন",
        "তিপ্পান্ন",
        "চুয়ান্ন",
        "পঞ্চান্ন",
        "ছাপ্পান্ন",
        "সাতান্ন",
        "আটান্ন",
        "ঊনষাট",
        "ষাট",
        "একষট্টি",
        "বাষট্টি",
        "তেষট্টি",
        "চৌষট্টি",
        "পঁয়ষট্টি",
        "ছেষট্টি",
        "সাতষট্টি",
        "আটষট্টি",
        "ঊনসত্তর",
        "সত্তর",
        "একাত্তর",
        "বাহাত্তর",
        "তিয়াত্তর",
        "চুয়াত্তর",
        "পঁচাত্তর",
        "ছিয়াত্তর",
        "সাতাত্তর",
        "আটাত্তর",
        "ঊনআশি",
        "আশি",
        "একাশি",
        "বিরাশি",
        "তিরাশি",
        "চুরাশি",
        "পঁচাশি",
        "ছিয়াশি",
        "সাতাশি",
        "আটাশি",
        "ঊননব্বই",
        "নব্বই",
        "একানব্বই",
        "বিরানব্বই",
        "তিরানব্বই",
        "চুরানব্বই",
        "পঁচানব্বই",
        "ছিয়ানব্বই",
        "সাতানব্বই",
        "আটানব্বই",
        "নিরানব্বই",
        "একশো",
    ];
    let mut n = 0u64;
    let mut overflow = false;
    for &d in digits {
        if let Some(next) = n.checked_mul(10).and_then(|v| v.checked_add(u64::from(d))) {
            n = next;
        } else {
            overflow = true;
            break;
        }
    }
    if !overflow {
        if n <= 100 {
            return WORDS[n as usize].to_string();
        }
        if n < 1000 {
            let hundreds = n / 100;
            let rem = n % 100;
            return if rem == 0 {
                format!("{} শো", WORDS[hundreds as usize])
            } else {
                format!("{} শো {}", WORDS[hundreds as usize], WORDS[rem as usize])
            };
        }
        if n < 100_000 {
            let thousands = n / 1000;
            let rem = n % 1000;
            return if rem == 0 {
                format!("{} হাজার", WORDS[thousands as usize])
            } else {
                format!(
                    "{} হাজার {}",
                    WORDS[thousands as usize],
                    bangla_number_words(&to_digits(rem))
                )
            };
        }
        if n < 10_000_000 {
            let lakhs = n / 100_000;
            let rem = n % 100_000;
            return if rem == 0 {
                format!("{} লাখ", WORDS[lakhs as usize])
            } else {
                format!(
                    "{} লাখ {}",
                    WORDS[lakhs as usize],
                    bangla_number_words(&to_digits(rem))
                )
            };
        }
        let crores = n / 10_000_000;
        let rem = n % 10_000_000;
        return if rem == 0 {
            format!("{} কোটি", bangla_number_words(&to_digits(crores)))
        } else {
            format!(
                "{} কোটি {}",
                bangla_number_words(&to_digits(crores)),
                bangla_number_words(&to_digits(rem))
            )
        };
    }
    digits
        .iter()
        .map(|&d| WORDS[d as usize])
        .collect::<Vec<_>>()
        .join(" ")
}

fn to_digits(n: u64) -> Vec<u8> {
    n.to_string().bytes().map(|b| b - b'0').collect()
}

/// Trim dead leading/trailing silence, normalize loudness to `target_rms`, and leave a short
/// natural breath tail so mixed-voice segments flow without awkward pauses or volume jumps.
pub fn polish_segment(mut speech: Speech, target_rms: f32) -> Speech {
    if speech.samples.is_empty() || speech.rate == 0 {
        return speech;
    }
    let rate = speech.rate as usize;
    let thr = 0.003f32;
    let Some(first) = speech.samples.iter().position(|x| x.abs() > thr) else {
        speech.samples.clear();
        return speech;
    };
    let last = speech
        .samples
        .iter()
        .rposition(|x| x.abs() > thr)
        .unwrap_or(first);
    let pad = (rate * 35) / 1000;
    let start = first.saturating_sub(pad);
    let end = (last + 1 + pad).min(speech.samples.len());
    let mut trimmed = speech.samples[start..end].to_vec();

    // Active RMS normalization (soft-capped at ±0.92 to avoid clipping).
    let rms = (trimmed.iter().map(|x| x * x).sum::<f32>() / trimmed.len().max(1) as f32).sqrt();
    if rms > 0.002 && target_rms > 0.0 {
        let peak = trimmed.iter().map(|x| x.abs()).fold(0.0f32, f32::max);
        let max_gain = if peak > 0.0 { 0.92 / peak } else { 1.0 };
        let gain = (target_rms / rms).clamp(0.25, 6.0).min(max_gain);
        for v in &mut trimmed {
            *v *= gain;
        }
    }
    // 5 ms fade in/out prevents boundary clicks.
    let fade = ((rate * 5) / 1000).min(trimmed.len() / 2);
    for i in 0..fade {
        let w = i as f32 / fade.max(1) as f32;
        trimmed[i] *= w;
        let tail = trimmed.len() - 1 - i;
        trimmed[tail] *= w;
    }
    // 55 ms natural breath gap before the next segment.
    trimmed.resize(trimmed.len() + (rate * 55) / 1000, 0.0);
    speech.samples = trimmed;
    speech
}

/// Sentences, so the first can play while the next is being made.
pub fn sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = text.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        cur.push(c);
        let end = matches!(c, '.' | '!' | '?' | '…' | '।' | '\n')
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
        assert_eq!(
            sentences("হয়েছে। ফাইলটি ডেস্কটপে আছে।"),
            vec!["হয়েছে।", "ফাইলটি ডেস্কটপে আছে।"]
        );
        assert_eq!(sentences("  "), Vec::<String>::new());
    }

    #[test]
    fn bangla_decomposed_forms_are_folded() {
        assert_eq!(normalize_bangla("হ\u{09AF}\u{09BC}েছে"), "হয়েছে");
        assert_eq!(normalize_bangla("ব\u{09A1}\u{09BC}"), "বড়");
        assert_eq!(normalize_bangla("ক\u{09C7}\u{09BE}ন"), "কোন");
        assert_eq!(normalize_bangla("1 থেকে 10।"), "এক থেকে দশ।");
        assert_eq!(normalize_bangla("৭, ৮, ৯, ১০।"), "সাত, আট, নয়, দশ।");
        assert_eq!(normalize_bangla("25"), "পঁচিশ");
        assert_eq!(normalize_bangla("100"), "একশো");
        assert_eq!(normalize_bangla("250"), "দুই শো পঞ্চাশ");
        assert_eq!(normalize_bangla("2026"), "দুই হাজার ছাব্বিশ");
        assert_eq!(normalize_bangla("150000"), "এক লাখ পঞ্চাশ হাজার");
        assert_eq!(normalize_bangla("20000000"), "দুই কোটি");
        assert_eq!(normalize_bangla("৩.৫"), "তিন দশমিক পাঁচ");
        assert_eq!(normalize_bangla("50%"), "পঞ্চাশ শতাংশ");
        assert_eq!(normalize_bangla("$10"), "ডলার দশ");
        assert_eq!(normalize_bangla("৳৫০০"), "টাকা পাঁচ শো");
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

    #[test]
    fn polish_segment_trims_silence_and_matches_rms() {
        let rate = 16_000u32;
        let mut samples = vec![0.0f32; 4_000]; // 250ms leading silence
        for i in 0..4_000 {
            samples.push((i as f32 * 0.1).sin() * 0.04);
        }
        samples.extend(vec![0.0f32; 6_000]); // 375ms trailing silence
        let out = polish_segment(
            Speech {
                rate,
                samples,
                took: Duration::ZERO,
            },
            0.08,
        );
        // Trimmed to ~250ms + 70ms edge pads + 55ms breath gap = ~375ms (6,000 samples).
        assert!(out.samples.len() < 7_000, "len={}", out.samples.len());
        let active_len = out.samples.len() - (rate as usize * 55) / 1000;
        let active = &out.samples[..active_len];
        let rms = (active.iter().map(|x| x * x).sum::<f32>() / active.len() as f32).sqrt();
        assert!((rms - 0.08).abs() < 0.015, "rms={rms}");
    }
}
