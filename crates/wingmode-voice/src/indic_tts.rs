//! Bengali text to speech with `sulabhkatiyar/indic-tiny-tts-bengali` (CC-BY-4.0) running
//! directly on the ONNX Runtime statically linked by `sherpa-onnx` (no Python, no GPL/espeak).
//!
//! Includes the shipped `bn.tsv.gz` English-to-Bengali transliteration lexicon (MIT/BSD) plus
//! a lightweight rule-based fallback so mixed Bangla + English sentences stay in one studio
//! voice with zero speaker, pitch, or loudness jumps.

use std::collections::HashMap;
use std::f64::consts::PI;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::time::Instant;

use flate2::read::GzDecoder;
use unicode_normalization::UnicodeNormalization;

use crate::ort_ffi::{Env, Input, Session};
use crate::tts::{Speech, normalize_bangla};
use crate::{Result, err};

/// Voices exposed by `indic-tiny-tts-bengali`: female (`bn_F`) and male (`bn_M`).
pub const BANGLA_VOICES: &[(&str, &str)] = &[("Female", "bn_F"), ("Male", "bn_M")];

const MIN_FRAMES: usize = 4;
/// Raw Vocos output from `indic-tiny-tts-bengali` is quiet (~0.018 RMS); boost to clear desktop level.
const TARGET_RMS: f32 = 0.085;

pub struct IndicBanglaVoice {
    _env: Env,
    text_encoder: Session,
    flow_decoder: Session,
    vocoder: Session,
    vocab: HashMap<char, i64>,
    add_blank: bool,
    sample_rate: u32,
    language_id: i64,
    speaker_ids: Vec<i64>,
    length_scales: Vec<f32>,
    style_id: i64,
    n_timesteps: usize,
    temperature: f32,
    pause_s: f32,
    mel_mean: f32,
    mel_std: f32,
    n_fft: usize,
    hop: usize,
    frame_multiple: usize,
    max_tokens: usize,
    lexicon: HashMap<String, String>,
}

impl IndicBanglaVoice {
    pub fn load(dir: &Path) -> Result<Self> {
        let cfg_text = std::fs::read_to_string(dir.join("config.json"))
            .map_err(|e| err(format!("Could not read config.json: {e}")))?;
        let cfg: serde_json::Value = serde_json::from_str(&cfg_text)
            .map_err(|e| err(format!("Invalid config.json: {e}")))?;
        let manifest_text = std::fs::read_to_string(dir.join("onnx").join("onnx_manifest.json"))
            .map_err(|e| err(format!("Could not read onnx_manifest.json: {e}")))?;
        let manifest: serde_json::Value = serde_json::from_str(&manifest_text)
            .map_err(|e| err(format!("Invalid onnx_manifest.json: {e}")))?;

        let sample_rate = cfg["sample_rate"].as_u64().unwrap_or(24_000) as u32;
        let add_blank = cfg["vocab"]["add_blank"].as_bool().unwrap_or(true);
        let mut vocab = HashMap::new();
        if let Some(syms) = cfg["vocab"]["symbols"].as_array() {
            for (idx, sym) in syms.iter().enumerate() {
                if let Some(s) = sym.as_str()
                    && let Some(ch_str) = s.strip_prefix("c:")
                    && let Some(ch) = ch_str.chars().next()
                    && ch_str.chars().count() == 1
                {
                    vocab.insert(ch, idx as i64);
                }
            }
        }
        if vocab.is_empty() {
            return Err(err("Bengali TTS vocabulary is empty."));
        }

        let syn = &cfg["synthesis"];
        let n_timesteps = syn["n_timesteps"].as_u64().unwrap_or(4).max(1) as usize;
        let temperature = syn["temperature"].as_f64().unwrap_or(0.667) as f32;
        let style_name = syn["style"].as_str().unwrap_or("read");
        let pause_s = syn["sentence_pause_s"].as_f64().unwrap_or(0.15) as f32;

        let language_id = cfg["ids"]["language"].as_i64().unwrap_or(3);
        let style_id = cfg["ids"]["styles"][style_name].as_i64().unwrap_or(0);
        let mut speaker_ids = Vec::with_capacity(BANGLA_VOICES.len());
        let mut length_scales = Vec::with_capacity(BANGLA_VOICES.len());
        for (_, key) in BANGLA_VOICES {
            speaker_ids.push(cfg["ids"]["speakers"][*key].as_i64().unwrap_or(6));
            length_scales.push(syn["length_scale"][*key].as_f64().unwrap_or(1.0) as f32);
        }

        let mel_mean = cfg["mel_stats"][0].as_f64().unwrap_or(-2.747_226_4) as f32;
        let mel_std = cfg["mel_stats"][1].as_f64().unwrap_or(2.233_519_8) as f32;
        let n_fft = cfg["vocoder"]["head"]["n_fft"].as_u64().unwrap_or(1024) as usize;
        let hop = cfg["vocoder"]["head"]["hop_length"].as_u64().unwrap_or(256) as usize;
        let frame_multiple = manifest["frame_multiple"].as_u64().unwrap_or(2).max(1) as usize;
        let max_tokens = manifest["max_tokens"].as_u64().unwrap_or(2048) as usize;

        let env = Env::new("wingmode-indic-tts")?;
        let threads = crate::stt::threads();
        let onnx = dir.join("onnx");
        let text_encoder = Session::load(&env, &onnx.join("text_encoder.onnx"), threads)?;
        let flow_decoder = Session::load(&env, &onnx.join("flow_decoder.onnx"), threads)?;
        let vocoder = Session::load(&env, &onnx.join("vocoder.onnx"), threads)?;

        let lexicon = load_lexicon(&dir.join("bn.tsv.gz"));

        Ok(Self {
            _env: env,
            text_encoder,
            flow_decoder,
            vocoder,
            vocab,
            add_blank,
            sample_rate,
            language_id,
            speaker_ids,
            length_scales,
            style_id,
            n_timesteps,
            temperature,
            pause_s,
            mel_mean,
            mel_std,
            n_fft,
            hop,
            frame_multiple,
            max_tokens,
            lexicon,
        })
    }

    /// Synthesize Bengali (or mixed Bengali + English) text with speaker `0` (female) or `1` (male).
    pub fn say(&self, text: &str, speaker: i32, speed: f32) -> Speech {
        let t0 = Instant::now();
        let spk_idx = speaker.clamp(0, (self.speaker_ids.len() as i32 - 1).max(0)) as usize;
        let spk_id = self.speaker_ids[spk_idx];
        let speed = speed.clamp(0.5, 2.0);
        let length_scale = self.length_scales[spk_idx] / speed;

        let prepared = self.prepare_text(text);
        let chunks = crate::tts::sentences(&prepared);
        if chunks.is_empty() {
            return Speech::default();
        }
        let pause_len = (self.pause_s * self.sample_rate as f32) as usize;
        let mut out = Vec::new();
        let mut rng = Rng::new(0x9E37_79B9_7F4A_7C15 ^ (spk_id as u64));

        for chunk in chunks {
            let ids = self.encode_ids(&chunk);
            if ids.is_empty() || ids.len() > self.max_tokens {
                continue;
            }
            match self.synth_chunk(&ids, spk_id, length_scale, &mut rng) {
                Ok(Some(wav)) => {
                    let polished = crate::tts::polish_segment(
                        Speech {
                            samples: wav,
                            rate: self.sample_rate,
                            took: std::time::Duration::ZERO,
                        },
                        TARGET_RMS,
                    );
                    if !polished.samples.is_empty() {
                        if !out.is_empty() && pause_len > 0 {
                            out.resize(out.len() + pause_len, 0.0);
                        }
                        out.extend_from_slice(&polished.samples);
                    }
                }
                Ok(None) => {}
                Err(e) => tracing::warn!("indic-tts: {e}"),
            }
        }
        Speech {
            samples: out,
            rate: self.sample_rate,
            took: t0.elapsed(),
        }
    }

    /// Normalize Bengali script, expand numbers, drop redundant English glosses, and transliterate
    /// remaining Latin words via `bn.tsv.gz` so one Bengali voice speaks everything smoothly.
    pub(crate) fn prepare_text(&self, text: &str) -> String {
        let cleaned = strip_gloss_and_quotes(text);
        let expanded = normalize_bangla(&cleaned);
        let translit = transliterate_latin(&expanded, &self.lexicon);
        // Unicode NFC decomposes ড়/ঢ়/য় into base + nukta (matching config.json vocab) and
        // folds Assamese ৰ/ৱ + invisible format chars.
        translit
            .nfc()
            .filter_map(|c| match c {
                '\u{09F0}' => Some('র'),
                '\u{09F1}' => Some('ব'),
                '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{FEFF}' | '\u{2060}' | '\u{00AD}' => None,
                '—' | '–' | ':' => Some(','),
                '(' | ')' | '[' | ']' | '{' | '}' | '/' | '\\' => Some(' '),
                _ => Some(c),
            })
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn encode_ids(&self, text: &str) -> Vec<i64> {
        let raw: Vec<i64> = text
            .chars()
            .map(|c| self.vocab.get(&c).copied().unwrap_or(1))
            .collect();
        if raw.is_empty() {
            return raw;
        }
        if !self.add_blank {
            return raw;
        }
        let mut out = vec![0i64; 2 * raw.len() + 1];
        for (i, id) in raw.into_iter().enumerate() {
            out[2 * i + 1] = id;
        }
        out
    }

    fn synth_chunk(
        &self,
        ids: &[i64],
        spk_id: i64,
        length_scale: f32,
        rng: &mut Rng,
    ) -> Result<Option<Vec<f32>>> {
        let tx = ids.len();
        let enc_out = self.text_encoder.run(
            &[
                ("tokens", Input::I64(ids, vec![1, tx as i64])),
                ("token_lengths", Input::I64(&[tx as i64], vec![1])),
                ("language", Input::I64(&[self.language_id], vec![1])),
                ("speaker", Input::I64(&[spk_id], vec![1])),
                ("style", Input::I64(&[self.style_id], vec![1])),
            ],
            &["mu_x", "logw", "cond"],
        )?;
        let mu_x = &enc_out[0];
        let logw = &enc_out[1];
        let cond = &enc_out[2];
        let c = mu_x.shape.get(1).copied().unwrap_or(100) as usize;

        let (w_ceil, y_len, y_pad) = durations(&logw.data, length_scale, self.frame_multiple);
        if y_len < MIN_FRAMES {
            return Ok(None);
        }
        let (mu_y, y_mask) = length_regulate(&mu_x.data, c, tx, &w_ceil, y_len, y_pad);

        let mut x: Vec<f32> = (0..(c * y_pad))
            .map(|_| rng.normal() * self.temperature)
            .collect();
        let t_span = linspace(0.0, 1.0, self.n_timesteps + 1);
        for step in 0..self.n_timesteps {
            let t = t_span[step];
            let dt = t_span[step + 1] - t;
            let dec_out = self.flow_decoder.run(
                &[
                    ("x", Input::F32(&x, vec![1, c as i64, y_pad as i64])),
                    ("mask", Input::F32(&y_mask, vec![1, 1, y_pad as i64])),
                    ("mu", Input::F32(&mu_y, vec![1, c as i64, y_pad as i64])),
                    ("t", Input::F32(&[t], vec![1])),
                    ("cond", Input::F32(&cond.data, cond.shape.clone())),
                ],
                &["v"],
            )?;
            let v = &dec_out[0].data;
            for (xi, vi) in x.iter_mut().zip(v.iter()) {
                *xi += dt * vi;
            }
        }

        // Slice [1, c, y_pad] -> [1, c, y_len] and denormalize mel.
        let mut mel = vec![0.0f32; c * y_len];
        for ch in 0..c {
            let src = &x[ch * y_pad..ch * y_pad + y_len];
            let dst = &mut mel[ch * y_len..(ch + 1) * y_len];
            for (d, s) in dst.iter_mut().zip(src.iter()) {
                *d = s * self.mel_std + self.mel_mean;
            }
        }

        let voc_out = self.vocoder.run(
            &[("mel", Input::F32(&mel, vec![1, c as i64, y_len as i64]))],
            &["real", "imag"],
        )?;
        let real = &voc_out[0];
        let imag = &voc_out[1];
        let freqs = real
            .shape
            .get(1)
            .copied()
            .unwrap_or(self.n_fft as i64 / 2 + 1) as usize;
        let frames = real.shape.get(2).copied().unwrap_or(y_len as i64) as usize;
        let mut wav = istft(&real.data, &imag.data, freqs, frames, self.n_fft, self.hop);
        for s in &mut wav {
            *s = s.clamp(-1.0, 1.0);
        }
        Ok(Some(wav))
    }
}

fn load_lexicon(path: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Ok(file) = File::open(path) else {
        tracing::warn!("indic-tts: lexicon missing at {}", path.display());
        return map;
    };
    let reader = BufReader::new(GzDecoder::new(file));
    for line in reader.lines().map_while(std::result::Result::ok) {
        if line.starts_with('#') {
            continue;
        }
        let mut cols = line.split('\t');
        if let (Some(latin), Some(native)) = (cols.next(), cols.next())
            && !latin.is_empty()
            && !native.is_empty()
        {
            map.insert(latin.to_ascii_lowercase(), native.to_string());
        }
    }
    map
}

/// Drops redundant parenthetical English echoes after Bengali text (`অ্যান্টিগ্রাভিটি (Antigravity)`
/// -> `অ্যান্টিগ্রাভিটি`) and strips wrapping quotes that cause awkward pauses.
fn strip_gloss_and_quotes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    let is_bn = |c: char| ('\u{0980}'..='\u{09FF}').contains(&c);
    while i < chars.len() {
        let c = chars[i];
        if c == '(' {
            let prev_bn = out
                .chars()
                .rev()
                .find(|ch| !ch.is_whitespace())
                .is_some_and(is_bn);
            if prev_bn && let Some(rel) = chars[i + 1..].iter().position(|&ch| ch == ')') {
                let inner: String = chars[i + 1..i + 1 + rel].iter().collect();
                let words = inner.split_whitespace().count();
                let latin_only = !inner.trim().is_empty()
                    && inner.chars().all(|ch| {
                        ch.is_ascii_alphabetic()
                            || ch.is_whitespace()
                            || matches!(ch, '-' | '.' | '\'')
                    });
                if latin_only && words <= 4 {
                    i += rel + 2;
                    continue;
                }
            }
        }
        let contraction = c == '\''
            && i > 0
            && chars[i - 1].is_ascii_alphabetic()
            && chars.get(i + 1).is_some_and(char::is_ascii_alphabetic);
        if matches!(c, '\'' | '"' | '‘' | '’' | '“' | '”') && !contraction {
            if !out.ends_with(' ') && !out.is_empty() {
                out.push(' ');
            }
        } else {
            out.push(c);
        }
        i += 1;
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Replace ASCII Latin words with Bengali phonetic spellings using `bn.tsv.gz` first and a
/// compact fallback transliterator for out-of-vocabulary words.
pub(crate) fn transliterate_latin(text: &str, lexicon: &HashMap<String, String>) -> String {
    let mut out = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].is_ascii_alphabetic() {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len()
            && (chars[i].is_ascii_alphabetic()
                || (chars[i] == '\'' && chars.get(i + 1).is_some_and(char::is_ascii_alphabetic)))
        {
            i += 1;
        }
        let word: String = chars[start..i].iter().collect();
        let parts = split_camel(&word);
        for (idx, part) in parts.iter().enumerate() {
            if idx > 0 {
                out.push(' ');
            }
            out.push_str(&transliterate_word(part, lexicon));
        }
    }
    out
}

fn split_camel(word: &str) -> Vec<&str> {
    let bytes = word.as_bytes();
    let mut parts = Vec::new();
    let mut start = 0;
    for i in 1..bytes.len() {
        if bytes[i].is_ascii_uppercase() && bytes[i - 1].is_ascii_lowercase() {
            parts.push(&word[start..i]);
            start = i;
        }
    }
    parts.push(&word[start..]);
    parts
}

fn transliterate_word(word: &str, lexicon: &HashMap<String, String>) -> String {
    let lower = word.to_ascii_lowercase();
    if let Some(fixed) = match lower.as_str() {
        "pause" => Some("পজ"),
        "ok" => Some("ওকে"),
        _ => None,
    } {
        return fixed.to_string();
    }
    if word.len() >= 2
        && word.len() <= 4
        && word.bytes().all(|b| b.is_ascii_uppercase())
        && matches!(
            word,
            "AI" | "PC"
                | "UI"
                | "OS"
                | "ID"
                | "TV"
                | "QR"
                | "API"
                | "URL"
                | "PDF"
                | "USB"
                | "CPU"
                | "GPU"
                | "RAM"
                | "SSD"
                | "HDD"
                | "SQL"
                | "CSV"
                | "PNG"
                | "JPG"
                | "ZIP"
                | "EXE"
                | "MSI"
                | "CSS"
                | "HTML"
                | "JSON"
                | "HTTP"
        )
    {
        return word
            .bytes()
            .map(spell_latin_letter)
            .collect::<Vec<_>>()
            .join(" ");
    }
    if let Some(native) = lexicon.get(&lower) {
        return native.clone();
    }
    if lower.ends_with('s')
        && lower.len() > 3
        && let Some(stem) = lexicon.get(&lower[..lower.len() - 1])
    {
        return format!("{stem}স");
    }
    fallback_translit(&lower)
}

fn spell_latin_letter(b: u8) -> &'static str {
    match b {
        b'A' => "এ",
        b'B' => "বি",
        b'C' => "সি",
        b'D' => "ডি",
        b'E' => "ই",
        b'F' => "এফ",
        b'G' => "জি",
        b'H' => "এইচ",
        b'I' => "আই",
        b'J' => "জে",
        b'K' => "কে",
        b'L' => "এল",
        b'M' => "এম",
        b'N' => "এন",
        b'O' => "ও",
        b'P' => "পি",
        b'Q' => "কিউ",
        b'R' => "আর",
        b'S' => "এস",
        b'T' => "টি",
        b'U' => "ইউ",
        b'V' => "ভি",
        b'W' => "ডাব্লিউ",
        b'X' => "এক্স",
        b'Y' => "ওয়াই",
        b'Z' => "জেড",
        _ => "",
    }
}

/// Lightweight phonetic fallback for OOV English words (e.g. brand/app names like `wingmode`).
fn fallback_translit(word: &str) -> String {
    let chars: Vec<char> = word.chars().collect();
    let mut out = String::with_capacity(word.len() * 3);
    let mut i = 0;
    let mut after_cons = false;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        let pair = match (c, next) {
            ('t', Some('h')) => Some(("থ", true)),
            ('s', Some('h')) => Some(("শ", true)),
            ('c', Some('h')) => Some(("চ", true)),
            ('p', Some('h')) => Some(("ফ", true)),
            ('k', Some('h')) => Some(("খ", true)),
            ('g', Some('h')) => Some(("ঘ", true)),
            ('n', Some('g')) => Some(("ং", false)),
            ('c', Some('k')) => Some(("ক", true)),
            ('e', Some('e')) | ('e', Some('a')) => {
                Some((if after_cons { "ী" } else { "ঈ" }, false))
            }
            ('o', Some('o')) => Some((if after_cons { "ু" } else { "উ" }, false)),
            ('o', Some('u')) | ('o', Some('w')) => {
                Some((if after_cons { "াউ" } else { "আউ" }, false))
            }
            ('a', Some('i')) | ('a', Some('y')) => {
                Some((if after_cons { "েই" } else { "এই" }, false))
            }
            _ => None,
        };
        if let Some((bn, cons)) = pair {
            if after_cons && cons && !out.ends_with('্') && !out.ends_with('ং') {
                // Keep plain adjacent consonants legible for Bengali TTS without forced clusters.
            }
            out.push_str(bn);
            after_cons = cons;
            i += 2;
            continue;
        }
        // Silent trailing 'e' after consonant (e.g. `mode` -> `মোড`).
        if c == 'e' && i + 1 == chars.len() && chars.len() > 2 && after_cons {
            break;
        }
        let (bn, cons) = match c {
            'a' => (if after_cons { "া" } else { "অ্যা" }, false),
            'e' => (if after_cons { "ে" } else { "এ" }, false),
            'i' | 'y' if after_cons => ("ি", false),
            'i' => ("ই", false),
            'o' => (if after_cons { "ো" } else { "ও" }, false),
            'u' => (if after_cons { "ু" } else { "উ" }, false),
            'y' => ("য়", true),
            'b' => ("ব", true),
            'c' => match next {
                Some('e' | 'i' | 'y') => ("স", true),
                _ => ("ক", true),
            },
            'd' => ("ড", true),
            'f' => ("ফ", true),
            'g' => ("গ", true),
            'h' => ("হ", true),
            'j' => ("জ", true),
            'k' => ("ক", true),
            'l' => ("ল", true),
            'm' => ("ম", true),
            'n' => ("ন", true),
            'p' => ("প", true),
            'q' => ("ক", true),
            'r' => ("র", true),
            's' => ("স", true),
            't' => ("ট", true),
            'v' => ("ভ", true),
            'w' => ("উ", false),
            'x' => ("ক্স", true),
            'z' => ("জ", true),
            _ => ("", false),
        };
        out.push_str(bn);
        after_cons = cons;
        i += 1;
    }
    out
}

fn linspace(start: f32, end: f32, steps: usize) -> Vec<f32> {
    if steps <= 1 {
        return vec![start];
    }
    let step = (end - start) / (steps - 1) as f32;
    let half = steps / 2;
    (0..steps)
        .map(|i| {
            if i < half {
                start + step * i as f32
            } else {
                end - step * (steps - 1 - i) as f32
            }
        })
        .collect()
}

fn durations(logw: &[f32], length_scale: f32, frame_multiple: usize) -> (Vec<f32>, usize, usize) {
    let w_ceil: Vec<f32> = logw
        .iter()
        .map(|&v| v.exp().ceil() * length_scale)
        .collect();
    let sum: f64 = w_ceil.iter().map(|&v| v as f64).sum();
    let y_len = (sum as f32).max(1.0) as usize;
    let y_pad = y_len.div_ceil(frame_multiple) * frame_multiple;
    (w_ceil, y_len, y_pad)
}

fn length_regulate(
    mu_x: &[f32],
    c: usize,
    tx: usize,
    w_ceil: &[f32],
    y_len: usize,
    y_pad: usize,
) -> (Vec<f32>, Vec<f32>) {
    let mut cum = Vec::with_capacity(tx);
    let mut acc = 0.0f64;
    for &w in w_ceil {
        acc += w as f64;
        cum.push(acc as f32);
    }
    let mut mu_y = vec![0.0f32; c * y_pad];
    let mut y_mask = vec![0.0f32; y_pad];
    for j in 0..y_pad {
        let jf = j as f32;
        let tok = cum.partition_point(|&v| v <= jf);
        if tok < tx && j < y_len {
            y_mask[j] = 1.0;
            for ch in 0..c {
                mu_y[ch * y_pad + j] = mu_x[ch * tx + tok];
            }
        }
    }
    (mu_y, y_mask)
}

/// Center-padded periodic-Hann inverse STFT in f64 (matches `torch.istft(center=True)`).
fn istft(
    real: &[f32],
    imag: &[f32],
    freqs: usize,
    frames: usize,
    n_fft: usize,
    hop: usize,
) -> Vec<f32> {
    let window: Vec<f64> = (0..n_fft)
        .map(|i| 0.5 - 0.5 * (2.0 * PI * i as f64 / n_fft as f64).cos())
        .collect();
    let total = n_fft + hop * frames.saturating_sub(1);
    let mut y = vec![0.0f64; total];
    let mut env = vec![0.0f64; total];
    let mut re = vec![0.0f64; n_fft];
    let mut im = vec![0.0f64; n_fft];
    let n_half = n_fft / 2;

    for t in 0..frames {
        re.fill(0.0);
        im.fill(0.0);
        for f in 0..freqs.min(n_half + 1) {
            let idx = f * frames + t;
            let r = real[idx] as f64;
            let m = imag[idx] as f64;
            re[f] = r;
            im[f] = m;
            if f > 0 && f < n_half {
                re[n_fft - f] = r;
                im[n_fft - f] = -m;
            }
        }
        ifft_radix2(&mut re, &mut im);
        let base = t * hop;
        for i in 0..n_fft {
            let w = window[i];
            y[base + i] += re[i] * w;
            env[base + i] += w * w;
        }
    }
    let pad = n_fft / 2;
    let end = total.saturating_sub(pad);
    if end <= pad {
        return Vec::new();
    }
    (pad..end)
        .map(|i| {
            let e = env[i];
            if e > 1e-11 { (y[i] / e) as f32 } else { 0.0 }
        })
        .collect()
}

fn ifft_radix2(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    debug_assert!(n.is_power_of_two());
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2usize;
    while len <= n {
        let ang = 2.0 * PI / len as f64;
        let wlen_re = ang.cos();
        let wlen_im = ang.sin();
        let half = len / 2;
        for start in (0..n).step_by(len) {
            let (mut wr, mut wi) = (1.0f64, 0.0f64);
            for k in 0..half {
                let u_re = re[start + k];
                let u_im = im[start + k];
                let v_re = re[start + k + half] * wr - im[start + k + half] * wi;
                let v_im = re[start + k + half] * wi + im[start + k + half] * wr;
                re[start + k] = u_re + v_re;
                im[start + k] = u_im + v_im;
                re[start + k + half] = u_re - v_re;
                im[start + k + half] = u_im - v_im;
                let nwr = wr * wlen_re - wi * wlen_im;
                wi = wr * wlen_im + wi * wlen_re;
                wr = nwr;
            }
        }
        len <<= 1;
    }
    let inv = 1.0 / n as f64;
    for i in 0..n {
        re[i] *= inv;
        im[i] *= inv;
    }
}

/// Deterministic xorshift64 + Box-Muller standard normal generator.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }

    fn u01(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        ((x >> 40) as f32 + 1.0) / ((1u64 << 24) as f32 + 2.0)
    }

    fn normal(&mut self) -> f32 {
        let u1 = self.u01();
        let u2 = self.u01();
        (-2.0 * u1.ln()).sqrt() * (2.0 * std::f32::consts::PI * u2).cos()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transliterate_uses_lexicon_and_fallback() {
        let mut lex = HashMap::new();
        lex.insert("complete".into(), "কমপ্লিট".into());
        lex.insert("file".into(), "ফাইল".into());
        let got = transliterate_latin("আমার file complete হয় নাই, wingmode!", &lex);
        assert!(got.contains("ফাইল"), "{got}");
        assert!(got.contains("কমপ্লিট"), "{got}");
        assert!(!got.chars().any(|c| c.is_ascii_alphabetic()), "{got}");
        assert_eq!(transliterate_latin("AI", &lex), "এ আই");
        assert_eq!(transliterate_latin("Pause", &lex), "পজ");
        assert_eq!(transliterate_latin("API", &lex), "এ পি আই");
        assert!(transliterate_latin("LeetCode", &lex).contains(' '));
    }

    #[test]
    fn istft_round_trips_dc_signal() {
        let n_fft = 16;
        let hop = 4;
        let freqs = n_fft / 2 + 1;
        let frames = 12;
        let mut real = vec![0.0f32; freqs * frames];
        let imag = vec![0.0f32; freqs * frames];
        // Exact STFT of a constant 0.5 signal with a periodic Hann window:
        // 0.5 * (0.5 - 0.5 * cos(2*pi*n/N)) -> bin 0 = 0.25*N, bin 1 = -0.125*N.
        for t in 0..frames {
            real[t] = 0.25 * n_fft as f32;
            real[frames + t] = -0.125 * n_fft as f32;
        }
        let wav = istft(&real, &imag, freqs, frames, n_fft, hop);
        assert!(!wav.is_empty());
        let mid = wav[wav.len() / 2];
        assert!((mid - 0.5).abs() < 1e-4, "mid={mid}");
    }

    #[test]
    #[ignore]
    fn synthesize_indic_tiny_samples() {
        let dir = crate::model::pack_installed(&crate::model::BANGLA_VOICE)
            .expect("indic-tiny-tts-bengali installed");
        let voice = IndicBanglaVoice::load(&dir).expect("load IndicBanglaVoice");
        let out_dir = std::env::temp_dir().join("wingmode-indic-tts-check");
        std::fs::create_dir_all(&out_dir).unwrap();
        let cases = [
            (
                "female_mixed.wav",
                0,
                "অ্যান্টিগ্রাভিটি (Antigravity) বর্তমানে 'Adding Bangla Voice To Wingmode' প্রজেক্টে কাজ করছে।",
            ),
            (
                "male_mixed.wav",
                1,
                "আমার assignment complete হয় নাই, help করতে পারবে?",
            ),
            (
                "female_numbers.wav",
                0,
                "এক থেকে দশ: 1, 2, 3, 4, 5, 6, 7, 8, 9, 10। দাম ৳500.25 বা $10।",
            ),
        ];
        for (name, spk, text) in cases {
            let prep = voice.prepare_text(text);
            let sp = voice.say(text, spk, 1.0);
            println!(
                "{name}: prep={prep} dur={:.2}s took={:.2}s rate={}",
                sp.length().as_secs_f64(),
                sp.took.as_secs_f64(),
                sp.rate
            );
            assert!(sp.samples.len() > sp.rate as usize, "too short: {name}");
            let path = out_dir.join(name);
            write_wav(&path, sp.rate, &sp.samples);
        }
    }

    fn write_wav(path: &Path, rate: u32, samples: &[f32]) {
        let mut f = std::io::BufWriter::new(File::create(path).unwrap());
        use std::io::Write;
        let data_bytes = (samples.len() * 2) as u32;
        f.write_all(b"RIFF").unwrap();
        f.write_all(&(36 + data_bytes).to_le_bytes()).unwrap();
        f.write_all(b"WAVEfmt ").unwrap();
        f.write_all(&16u32.to_le_bytes()).unwrap();
        f.write_all(&1u16.to_le_bytes()).unwrap();
        f.write_all(&1u16.to_le_bytes()).unwrap();
        f.write_all(&rate.to_le_bytes()).unwrap();
        f.write_all(&(rate * 2).to_le_bytes()).unwrap();
        f.write_all(&2u16.to_le_bytes()).unwrap();
        f.write_all(&16u16.to_le_bytes()).unwrap();
        f.write_all(b"data").unwrap();
        f.write_all(&data_bytes.to_le_bytes()).unwrap();
        for &s in samples {
            let v = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
            f.write_all(&v.to_le_bytes()).unwrap();
        }
    }
}
