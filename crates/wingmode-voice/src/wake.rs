//! "Hey Wingmode": a small model that knows only this phrase listens to the microphone.
//! What it hears stays in memory for a moment and is thrown away.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sherpa_onnx::{
    KeywordSpotter, KeywordSpotterConfig, OnlineModelConfig, OnlineStream,
    OnlineTransducerModelConfig,
};

use crate::play::Player;
use crate::{Recorder, Result, err};

/// "Hey Wingmode" in the pieces the model knows, with "mode" as a word and as an ending.
const PHRASE: &str = "▁HE Y ▁W ING ▁MO DE\n▁HE Y ▁W ING MO DE\n";
/// The most eager of six settings tried on made voices: it heard the phrase 72 times of 76 (64 in
/// noise) and had no false alarm in 17 minutes of speech and 48 phrases that sound alike.
const SCORE: f32 = 3.0;
const THRESHOLD: f32 = 0.1;
/// How often the new audio is looked at.
const EVERY: Duration = Duration::from_millis(80);
/// The phrase and what was said right behind it, for the recording that follows.
const KEEP: Duration = Duration::from_millis(1800);
/// No audio for this long: the microphone was unplugged or Windows took it. Open it again.
const SILENT: Duration = Duration::from_secs(3);

struct Spotter {
    engine: KeywordSpotter,
    stream: OnlineStream,
}

impl Spotter {
    fn load(dir: &Path) -> Result<Self> {
        let file = |f: &str| Some(dir.join(f).to_string_lossy().into_owned());
        let engine = KeywordSpotter::create(&KeywordSpotterConfig {
            model_config: OnlineModelConfig {
                transducer: OnlineTransducerModelConfig {
                    encoder: file(crate::model::WAKE.files[0]),
                    decoder: file(crate::model::WAKE.files[1]),
                    joiner: file(crate::model::WAKE.files[2]),
                },
                tokens: file("tokens.txt"),
                num_threads: 1,
                provider: Some("cpu".into()),
                ..Default::default()
            },
            keywords_score: SCORE,
            keywords_threshold: THRESHOLD,
            keywords_buf: Some(PHRASE.into()),
            ..Default::default()
        })
        .ok_or_else(|| {
            err(format!(
                "The wake word model in {} could not be loaded.",
                dir.display()
            ))
        })?;
        let stream = engine.create_stream();
        Ok(Self { engine, stream })
    }

    /// Whether the phrase ended in this piece of audio.
    fn hears(&self, rate: u32, samples: &[f32]) -> bool {
        self.stream.accept_waveform(rate as i32, samples);
        while self.engine.is_ready(&self.stream) {
            self.engine.decode(&self.stream);
            if self
                .engine
                .get_result(&self.stream)
                .is_some_and(|r| !r.keyword.is_empty())
            {
                self.engine.reset(&self.stream);
                return true;
            }
        }
        false
    }
}

/// Listens for the phrase until it is heard or this is dropped.
pub struct Wake {
    stop: Arc<AtomicBool>,
    heard: Arc<Mutex<Option<Result<Recorder>>>>,
}

impl Wake {
    /// Starts to listen with the model in `dir`. `tell` is called once, when there is something
    /// for [`Wake::heard`].
    pub fn start(dir: &Path, tell: impl Fn() + Send + 'static) -> Self {
        let wake = Self {
            stop: Arc::default(),
            heard: Arc::default(),
        };
        let (dir, stop, heard) = (dir.to_owned(), wake.stop.clone(), wake.heard.clone());
        std::thread::spawn(move || {
            if let Some(r) = listen(&dir, &stop).transpose() {
                *heard.lock().unwrap_or_else(|p| p.into_inner()) = Some(r);
                tell();
            }
        });
        wake
    }

    /// The running recording, once the phrase was heard: it goes on with what is said next.
    pub fn heard(&self) -> Option<Result<Recorder>> {
        self.heard.lock().unwrap_or_else(|p| p.into_inner()).take()
    }
}

impl Drop for Wake {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// `None` if it was stopped first.
fn listen(dir: &Path, stop: &AtomicBool) -> Result<Option<Recorder>> {
    let spotter = Spotter::load(dir)?;
    let mut rec = Recorder::start()?;
    let mut fed = Duration::ZERO;
    let mut last = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(EVERY);
        let new = rec.since(fed);
        if !new.samples.is_empty() {
            fed = rec.keep_last(KEEP, fed + new.duration());
            last = Instant::now();
            if spotter.hears(new.rate, &new.samples) {
                rec.begin_again();
                return Ok(Some(rec));
            }
        } else if last.elapsed() > SILENT {
            last = Instant::now();
            if let Ok(r) = Recorder::start() {
                rec = r;
                fed = Duration::ZERO;
            }
        }
    }
    Ok(None)
}

/// `text` without the wake phrase it starts with, in the ways Parakeet writes it down.
pub fn without_phrase(text: &str) -> &str {
    let mut at = 0;
    for word in text.split_inclusive(char::is_whitespace).take(4) {
        at += word.len();
        let word: String = word
            .chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect();
        match word.as_str() {
            "wingmode" | "mode" => {
                return text[at..].trim_start_matches(|c: char| !c.is_alphanumeric());
            }
            "" | "hey" | "hay" | "hi" | "a" | "wing" | "wings" | "wind" | "win" | "when" => {}
            _ => break,
        }
    }
    text
}

/// Two short rising notes: the phrase was heard, go on.
pub fn chime() {
    std::thread::spawn(|| {
        const RATE: u32 = 48_000;
        let note = |hz: f32| {
            let n = RATE as usize * 70 / 1000;
            (0..n).map(move |i| {
                let t = i as f32 / RATE as f32;
                let fade = (i as f32 / n as f32 * std::f32::consts::PI).sin();
                (t * hz * std::f32::consts::TAU).sin() * fade * 0.12
            })
        };
        let sound: Vec<f32> = note(660.0).chain(note(880.0)).collect();
        if let Ok(p) = Player::start() {
            p.push(&sound, RATE);
            std::thread::sleep(Duration::from_millis(400));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_phrase_is_cut_off_and_nothing_else() {
        assert_eq!(
            without_phrase("Hey Wing Mode, open the calculator."),
            "open the calculator."
        );
        assert_eq!(without_phrase("Hey Wingmode. Stop!"), "Stop!");
        assert_eq!(without_phrase("mode open Notepad"), "open Notepad");
        assert_eq!(without_phrase("Hey Wingmode."), "");
        for whole in ["Turn on dark mode", "Open the wing mode page", "", "żółć"] {
            assert_eq!(without_phrase(whole), whole);
        }
    }
}
