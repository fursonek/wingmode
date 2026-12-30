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

use crate::echo::Ear;
use crate::play::Player;
use crate::{Recorder, Result, err};

/// "Hey Wingmode" in the pieces the model knows, each with its boost and its threshold. A "w" said
/// near a "v" comes out as "having mode" or "having month": those need a surer match, since
/// people do say "having much".
///
/// The first two heard the phrase 72 times of 76 from made voices (64 in noise), with no false
/// alarm in 17 minutes of speech. The others heard 5 of 7 from a person the first two never heard.
const PHRASE: &str = "\
▁HE Y ▁W ING ▁MO DE :3.0 #0.1
▁HE Y ▁W ING MO DE :3.0 #0.1
▁HAVING ▁MO DE :1.0 #0.25
▁HA M ING ▁MO DE :1.0 #0.25
▁HAVING ▁MO N TH :1.0 #0.25
▁HA M ING ▁MO N TH :1.0 #0.25
▁HAVING ▁MUCH :1.0 #0.25
";
/// How often the new audio is looked at.
const EVERY: Duration = Duration::from_millis(80);
/// The phrase and what was said right behind it, for the recording that follows.
const KEEP: Duration = Duration::from_millis(1800);
/// The same when it was said over an answer: the rest would be the answer.
const KEEP_OVER_ANSWER: Duration = Duration::from_millis(300);
/// No audio for this long: the microphone was unplugged or Windows took it. Open it again.
const SILENT: Duration = Duration::from_secs(3);

/// The model misses a quiet voice, and many laptop microphones are quiet: this brings speech to
/// one loudness.
struct Gain {
    /// The loudest lately.
    peak: f32,
}

impl Gain {
    const LOUD: f32 = 0.4;
    /// At most 100 times louder, so a silent room stays quiet.
    const FAINT: f32 = Self::LOUD / 100.0;
    /// How much of `peak` is left after a second.
    const FADE: f32 = 0.8;

    fn lift(&mut self, rate: u32, samples: &[f32]) -> Vec<f32> {
        let secs = samples.len() as f32 / rate.max(1) as f32;
        let now = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        self.peak = (self.peak * Self::FADE.powf(secs))
            .max(now)
            .max(Self::FAINT);
        samples.iter().map(|s| s * Self::LOUD / self.peak).collect()
    }
}

struct Spotter {
    engine: KeywordSpotter,
    stream: OnlineStream,
    gain: Gain,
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
        Ok(Self {
            engine,
            stream,
            gain: Gain { peak: 0.0 },
        })
    }

    /// Whether the phrase ended in this piece of audio.
    fn hears(&mut self, rate: u32, samples: &[f32]) -> bool {
        let samples = self.gain.lift(rate, samples);
        self.stream.accept_waveform(rate as i32, &samples);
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
    let mut spotter = Spotter::load(dir)?;
    let mut rec = Recorder::start()?;
    let mut ear = Ear::new(rec.rate());
    let mut fed = Duration::ZERO;
    let mut last = Instant::now();
    let mut looked = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(EVERY);
        // A headset was plugged in: listen there.
        let moved = looked.elapsed() > SILENT && {
            looked = Instant::now();
            !rec.is_default()
        };
        let new = rec.since(fed);
        if !new.samples.is_empty() && !moved {
            fed = rec.keep_last(KEEP, fed + new.duration());
            last = Instant::now();
            let (rate, samples) = ear.hear(&new.samples);
            if spotter.hears(rate, &samples) {
                if ear.busy() {
                    rec.keep_last(KEEP_OVER_ANSWER, fed);
                }
                rec.begin_again();
                return Ok(Some(rec));
            }
        } else if moved || last.elapsed() > SILENT {
            last = Instant::now();
            if let Ok(r) = Recorder::start() {
                rec = r;
                ear = Ear::new(rec.rate());
                // The engine ends the whole app if the rate changes within a stream.
                spotter.stream = spotter.engine.create_stream();
                fed = Duration::ZERO;
            }
        }
    }
    Ok(None)
}

/// `text` without the wake phrase it starts with, in the ways Parakeet writes it down. If the
/// phrase `woke` this recording, also in the ways that are ordinary words otherwise, and behind
/// the last words of an answer that it cut off.
pub fn without_phrase(text: &str, woke: bool) -> &str {
    if let Some(rest) = behind_phrase(text, woke) {
        return rest;
    }
    let is_start = |w: &str| {
        let w = w.to_lowercase();
        ["hey", "hay", "having", "heaving", "hamming"].contains(&w.as_str())
    };
    let mut at = 0;
    for word in text.split_inclusive(char::is_whitespace).take(12) {
        if woke
            && is_start(word.trim())
            && let Some(rest) = behind_phrase(&text[at..], woke)
        {
            return rest;
        }
        at += word.len();
    }
    text
}

/// What follows the phrase, if `text` starts with it.
fn behind_phrase(text: &str, woke: bool) -> Option<&str> {
    let mut at = 0;
    let mut having = false;
    for word in text.split_inclusive(char::is_whitespace).take(4) {
        at += word.len();
        let word: String = word
            .chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect();
        let ends = match word.as_str() {
            "wingmode" | "mode" => true,
            "much" | "mud" | "mod" | "mood" | "month" | "wood" | "more" => having,
            "having" | "heaving" | "hammering" | "haming" | "hamming" if woke => {
                having = true;
                false
            }
            "" | "hey" | "hay" | "hi" | "a" | "wing" | "wings" | "wind" | "win" | "when" => false,
            _ => break,
        };
        if ends {
            let rest = text[at..].trim_start_matches(|c: char| !c.is_alphanumeric());
            // People say it twice when nothing seems to happen.
            return Some(behind_phrase(rest, woke).unwrap_or(rest));
        }
    }
    None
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
    fn a_quiet_voice_is_lifted_and_a_silent_room_is_not() {
        let peak_of = |level: f32| {
            let mut g = Gain { peak: 0.0 };
            let out = g.lift(16_000, &[level, -level / 2.0]);
            assert_eq!(out[1], -out[0] / 2.0);
            out[0]
        };
        for level in [1.0, 0.4, 0.02, 0.005] {
            assert!((peak_of(level) - 0.4).abs() < 1e-4, "{level}");
        }
        assert!(peak_of(0.0002) < 0.03);
        assert_eq!(peak_of(0.0), 0.0);
        // A slammed door makes it deaf for some seconds, not for good.
        let mut g = Gain { peak: 1.0 };
        for _ in 0..100 {
            g.lift(16_000, &[0.0; 1_600]);
        }
        assert!(g.lift(16_000, &[0.04])[0] > 0.1);
    }

    #[test]
    fn the_phrase_is_cut_off_and_nothing_else() {
        assert_eq!(
            without_phrase("Hey Wing Mode, open the calculator.", false),
            "open the calculator."
        );
        assert_eq!(without_phrase("Hey Wingmode. Stop!", false), "Stop!");
        assert_eq!(without_phrase("mode open Notepad", false), "open Notepad");
        assert_eq!(without_phrase("Hey Wingmode.", false), "");
        for whole in ["Turn on dark mode", "Open the wing mode page", "", "żółć"] {
            assert_eq!(without_phrase(whole, false), whole);
            assert_eq!(without_phrase(whole, true), whole);
        }
        let cut = "list is on the desktop. Hey Wingmode, open Gmail";
        assert_eq!(without_phrase(cut, true), "open Gmail");
        assert_eq!(without_phrase(cut, false), cut);
        // How Parakeet wrote it for a person whose "w" is near a "v".
        for heard in [
            "Having mode. Having mode.",
            "Having mud, heaving wood, having wood.",
        ] {
            assert_eq!(without_phrase(heard, true), "");
        }
        assert_eq!(
            without_phrase("Having much, open Gmail", true),
            "open Gmail"
        );
        for whole in ["Having much fun", "having lunch at one"] {
            assert_eq!(without_phrase(whole, false), whole);
        }
        assert_eq!(
            without_phrase("having lunch at one", true),
            "having lunch at one"
        );
    }
}
