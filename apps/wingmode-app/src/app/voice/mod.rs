//! Voice: speak a task instead of typing it. Parakeet runs on this computer; no audio leaves it.
//!
//! Press Ctrl+Space (or the Island's mark) and speak: a tap listens hands-free until you stop
//! talking, holding it is push to talk. When `voice_send` is on the words fly straight away;
//! otherwise they wait in the typing field. While a flight runs, saying "stop" stops it. At a
//! hold, voice can only say no: approving always takes a physical press.

mod panel;

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use wingmode_overlay::Tone;
use wingmode_voice::endpoint::State;
use wingmode_voice::{Engine, Recorder, Transcript, model};

use super::WingmodeApp;
use super::settings::Tab;

/// Bars in the waveform.
const BARS: usize = 56;

type Slot<T> = Arc<Mutex<Option<Result<T, String>>>>;

struct Install {
    done: Arc<AtomicU64>,
    total: Arc<AtomicU64>,
    cancel: Arc<AtomicBool>,
    result: Slot<PathBuf>,
}

/// Hold Ctrl+Space (or the mark) at least this long and it is push to talk.
const PTT_AFTER: f64 = 0.32;
/// Words are written down as you speak this often (a re-read of everything so far).
const PARTIAL_EVERY: f64 = 0.6;
/// Past this much audio the running transcript stops (each re-read grows with it).
const PARTIAL_MAX: Duration = Duration::from_secs(25);
const NOTHING_HEARD: &str = "Nothing heard. Try again, a little closer";
/// The follow-up stays open this long for someone to start talking.
pub(super) const FOLLOW_SECS: f64 = 7.0;

/// What the words are for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Purpose {
    /// A new task.
    #[default]
    Task,
    /// Said over a running flight: "stop".
    Barge,
    /// The reply to a hold: only "no" counts.
    Hold,
    /// A follow-up after a result (opens by itself, closes if nobody talks).
    Follow,
}

#[derive(Default)]
pub(super) struct Voice {
    engine: Arc<OnceLock<Result<Engine, String>>>,
    loading: bool,
    rec: Option<Recorder>,
    /// Pretend to listen (`--demo voice`).
    demo_listening: bool,
    started: f64,
    levels: VecDeque<f32>,
    last_level: f64,
    work: Option<Slot<Transcript>>,
    /// Fly the words as soon as they are written down (the person stopped talking).
    send_after: bool,
    /// The European 25 (Parakeet) model being downloaded.
    parakeet_install: Option<Install>,
    parakeet_error: Option<String>,
    /// The Bangla (IndicConformer) model being downloaded.
    bangla_install: Option<Install>,
    bangla_error: Option<String>,
    /// The natural voice (Supertonic 3) being downloaded.
    speech_install: Option<Install>,
    speech_error: Option<String>,
    /// The Bengali voice being downloaded.
    bangla_speech_install: Option<Install>,
    bangla_speech_error: Option<String>,
    /// Runtime microphone or recognition error.
    error: Option<String>,
    pub purpose: Purpose,
    /// The talk press (key or mark) is down since this time: push to talk once it is long.
    press: Option<f64>,
    /// What has been heard so far, re-read every `PARTIAL_EVERY`.
    pub partial: String,
    partial_work: Option<Slot<Transcript>>,
    last_partial: f64,
    /// The follow-up closes at this time unless someone is talking.
    pub follow_until: f64,
    /// The last thing said over a flight or a hold, and when.
    pub reply: Option<(String, Purpose, f64)>,
}

impl Voice {
    pub fn listening(&self) -> bool {
        self.rec.is_some() || self.demo_listening
    }
    pub fn transcribing(&self) -> bool {
        self.work.is_some()
    }
    pub fn level(&self) -> f32 {
        self.levels.back().copied().unwrap_or(0.65).clamp(0.15, 1.0)
    }
    /// The microphone is open, or the words are being written down.
    pub fn busy(&self) -> bool {
        self.listening() || self.transcribing()
    }
    /// The talk key (or the mark) is being held: push to talk.
    pub fn held(&self, now: f64) -> bool {
        self.press.is_some_and(|p| now - p >= PTT_AFTER)
    }
    /// Someone has started talking (the microphone heard speech).
    pub fn heard(&self) -> bool {
        self.demo_listening || self.rec.as_ref().is_some_and(|r| r.heard())
    }
}

/// "Stop", "nie", "anuluj": the words that stop a flight or skip a hold.
pub(super) fn says_no(text: &str) -> bool {
    const NO: [&str; 20] = [
        "no",
        "nope",
        "stop",
        "cancel",
        "skip",
        "don't",
        "nie",
        "stój",
        "stoj",
        "przestań",
        "przestan",
        "anuluj",
        "pomiń",
        "pomin",
        // Bengali: "no", "stop", "stop (formal)", "cancel", "skip".
        "না",
        "থামো",
        "থামুন",
        "বাতিল",
        "বাদ",
        "স্কিপ",
    ];
    words(text).any(|w| NO.contains(&w.as_str()))
}

/// "Yes", "tak", "ok": heard, but a hold still needs a press.
pub(super) fn says_yes(text: &str) -> bool {
    const YES: [&str; 9] = [
        "yes",
        "yeah",
        "ok",
        "okay",
        "sure",
        "tak",
        "dobra",
        "zgoda",
        "potwierdzam",
    ];
    words(text).any(|w| YES.contains(&w.as_str()))
}

fn words(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !(c.is_alphanumeric() || matches!(c, '\'' | '\u{09BC}' | '\u{09CD}')))
        .filter(|w| !w.is_empty())
        .map(|w| w.to_lowercase())
}

impl WingmodeApp {
    /// The microphone button, or Enter while listening: start, or stop and write it down.
    pub(super) fn toggle_voice(&mut self, ctx: &egui::Context) {
        self.speech.stop();
        if self.voice.transcribing() {
            return;
        }
        if self.voice.demo_listening {
            self.voice.demo_listening = false;
            return;
        }
        if self.voice.listening() {
            // A click or Enter mid-sentence: same as stopping to talk.
            self.finish_listening(ctx);
            return;
        }
        let purpose = self.talk_purpose();
        self.begin_listening(ctx, purpose);
    }

    /// What talking now would be for.
    fn talk_purpose(&self) -> Purpose {
        if self.hold.is_some() {
            Purpose::Hold
        } else if self.flying() {
            Purpose::Barge
        } else {
            Purpose::Task
        }
    }

    /// The talk press went down (Ctrl+Space or the mark).
    pub(super) fn talk_down(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        self.speech.stop();
        if self.voice.transcribing() {
            return;
        }
        if self.voice.listening() {
            if self.voice.purpose == Purpose::Follow && !self.voice.heard() {
                // The follow-up was open: this is a new task, and maybe push to talk.
                self.voice.purpose = Purpose::Task;
                self.voice.press = Some(now);
            } else {
                // Hands-free and talking: a tap ends it.
                self.finish_listening(ctx);
            }
            return;
        }
        let purpose = self.talk_purpose();
        if self.begin_listening(ctx, purpose) {
            self.voice.press = Some(now);
        }
    }

    /// The talk press came up after `held` seconds: short, keep listening hands-free; long, it
    /// was push to talk and the words go.
    pub(super) fn talk_up(&mut self, ctx: &egui::Context, held: Option<f64>) {
        let now = ctx.input(|i| i.time);
        let Some(p) = self.voice.press.take() else {
            return;
        };
        if held.unwrap_or(now - p) >= PTT_AFTER {
            self.finish_listening(ctx);
        }
    }

    /// Opens the microphone. False if there is no speech model yet (the typing field opens
    /// instead) or the microphone failed (Settings say why).
    pub(super) fn begin_listening(&mut self, ctx: &egui::Context, purpose: Purpose) -> bool {
        let now = ctx.input(|i| i.time);
        let pack = self.selected_stt_pack();
        let Some(dir) = model::pack_installed(pack) else {
            if purpose == Purpose::Task {
                let downloading = if pack.name == model::BANGLA_STT.name {
                    self.voice.bangla_install.is_some()
                } else {
                    self.voice.parakeet_install.is_some()
                };
                let words = if downloading {
                    "Type it: voice is still downloading"
                } else {
                    "Type it, or get voice in Settings"
                };
                self.notify(Tone::Amber, words, now + 5.0);
                // The typing placeholder hides notices when text is already typed.
                if self.task.trim().is_empty() {
                    self.open_typing();
                } else {
                    self.open_page(Tab::Voice, now);
                }
            }
            return false;
        };
        self.voice.error = None;
        self.notice = None;
        if matches!(self.voice.engine.get(), Some(Err(_))) {
            // It failed last time (a broken download, no memory): try again.
            self.forget_engine();
        }
        if !self.voice.loading {
            // Load the model while the person speaks; it takes a second or two.
            self.voice.loading = true;
            let engine = self.voice.engine.clone();
            let voice_model = self.settings.voice_model.clone();
            std::thread::spawn(move || {
                let _ = engine.set(Engine::load(&dir, &voice_model).map_err(|e| e.to_string()));
            });
        }
        match Recorder::start() {
            Ok(rec) => {
                self.speech.stop();
                self.voice.rec = Some(rec);
                self.voice.purpose = purpose;
                self.voice.press = None;
                self.voice.started = now;
                self.voice.last_partial = now;
                self.voice.partial.clear();
                self.voice.partial_work = None;
                self.voice.levels.clear();
                true
            }
            Err(e) => {
                self.voice.error = Some(e.to_string());
                if purpose == Purpose::Task {
                    self.open_page(Tab::Voice, now);
                }
                false
            }
        }
    }

    /// Throw the recording (or in-flight transcription) away (Esc).
    pub(super) fn cancel_listening(&mut self) {
        self.voice.rec = None;
        self.voice.work = None;
        self.voice.press = None;
        self.voice.partial_work = None;
        self.voice.partial.clear();
        self.voice.send_after = false;
        self.voice.demo_listening = false;
    }

    fn finish_listening(&mut self, ctx: &egui::Context) {
        self.voice.press = None;
        self.voice.partial_work = None;
        let Some(rec) = self.voice.rec.take() else {
            return;
        };
        self.voice.send_after = self.settings.voice_send
            || matches!(self.voice.purpose, Purpose::Barge | Purpose::Hold);
        let audio = rec.stop();
        let slot: Slot<Transcript> = Arc::default();
        self.voice.work = Some(slot.clone());
        let engine = self.voice.engine.clone();
        let prefer_bangla = self.settings.prefer_bangla;
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let mut waited = Duration::ZERO;
            let result = loop {
                if let Some(e) = engine.get() {
                    break match e {
                        Ok(p) => Ok(p.transcribe_with(audio.rate, &audio.samples, prefer_bangla)),
                        Err(e) => Err(e.clone()),
                    };
                }
                if waited > Duration::from_secs(60) {
                    break Err("The voice model took too long to load.".into());
                }
                std::thread::sleep(Duration::from_millis(15));
                waited += Duration::from_millis(15);
            };
            *slot.lock().unwrap_or_else(|p| p.into_inner()) = Some(result);
            ctx.request_repaint();
        });
    }

    /// Called every frame: levels, words so far, finished transcriptions and downloads.
    pub(super) fn poll_voice(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        if let Some(rec) = &self.voice.rec {
            if now - self.voice.last_level >= 0.045 {
                self.voice.last_level = now;
                push_level(&mut self.voice.levels, rec.level());
            }
            let state = rec.state();
            let held = self.voice.press.is_some();
            let quiet_purpose = self.voice.purpose != Purpose::Task;
            if self.voice.purpose == Purpose::Follow
                && !rec.heard()
                && now >= self.voice.follow_until
            {
                // Nobody followed up: close quietly.
                self.cancel_listening();
            } else if state == State::Nothing && !held {
                self.cancel_listening();
                if !quiet_purpose {
                    self.notify(Tone::Amber, NOTHING_HEARD, now + 4.0);
                }
            } else if (state == State::Ended && !held)
                || rec.elapsed() >= wingmode_voice::capture::MAX
            {
                self.finish_listening(ctx);
            } else if rec.heard()
                && self.voice.partial_work.is_none()
                && now - self.voice.last_partial >= PARTIAL_EVERY
                && rec.elapsed() < PARTIAL_MAX
                && let Some(Ok(_)) = self.voice.engine.get()
            {
                // Write down what has been said so far, so the words appear while speaking.
                self.voice.last_partial = now;
                let audio = rec.snapshot();
                let slot: Slot<Transcript> = Arc::default();
                self.voice.partial_work = Some(slot.clone());
                let engine = self.voice.engine.clone();
                let prefer_bangla = self.settings.prefer_bangla;
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    if let Some(Ok(p)) = engine.get() {
                        let t = p.transcribe_with(audio.rate, &audio.samples, prefer_bangla);
                        *slot.lock().unwrap_or_else(|p| p.into_inner()) = Some(Ok(t));
                        ctx.request_repaint();
                    }
                });
            }
            ctx.request_repaint_after(Duration::from_millis(30));
        } else if self.voice.demo_listening {
            if now - self.voice.last_level >= 0.045 {
                self.voice.last_level = now;
                let t = now as f32;
                let speech = (0.5 + 0.5 * (t * 2.3).sin()) * (0.6 + 0.4 * (t * 7.1).sin().abs());
                push_level(&mut self.voice.levels, speech.clamp(0.05, 1.0));
            }
            ctx.request_repaint_after(Duration::from_millis(30));
        }

        let partial = self
            .voice
            .partial_work
            .as_ref()
            .and_then(|w| w.lock().ok().and_then(|mut g| g.take()));
        if let Some(result) = partial {
            self.voice.partial_work = None;
            if let Ok(t) = result
                && self.voice.listening()
                && !t.text.is_empty()
            {
                self.voice.partial = t.text;
            }
        }

        let done = self
            .voice
            .work
            .as_ref()
            .and_then(|w| w.lock().ok().and_then(|mut g| g.take()));
        if let Some(result) = done {
            self.voice.work = None;
            let purpose = self.voice.purpose;
            match result {
                Ok(t) if t.text.is_empty() => {
                    if purpose == Purpose::Task {
                        self.notify(Tone::Amber, NOTHING_HEARD, now + 4.0);
                    }
                }
                Ok(t) => {
                    tracing::info!(
                        "voice: {:.1} s of audio in {} ms",
                        t.audio.as_secs_f64(),
                        t.took.as_millis()
                    );
                    self.voice.partial = t.text.clone();
                    self.heard_words(ctx, purpose, t.text);
                }
                Err(e) => {
                    self.voice.error = Some(e);
                    self.open_page(Tab::Voice, now);
                }
            }
        }

        let installed = self
            .voice
            .parakeet_install
            .as_ref()
            .and_then(|i| i.result.lock().ok().and_then(|mut g| g.take()));
        if let Some(result) = installed {
            self.voice.parakeet_install = None;
            match result {
                Ok(_) => {
                    let words = format!("Voice is ready: press {}", self.shortcut.label());
                    self.notify(Tone::Ice, words, now + 6.0);
                }
                Err(e) => self.voice.parakeet_error = Some(e),
            }
        }
        let installed = self
            .voice
            .bangla_install
            .as_ref()
            .and_then(|i| i.result.lock().ok().and_then(|mut g| g.take()));
        if let Some(result) = installed {
            self.voice.bangla_install = None;
            match result {
                Ok(_) => {
                    let words = format!("Voice is ready: press {}", self.shortcut.label());
                    self.notify(Tone::Ice, words, now + 6.0);
                }
                Err(e) => self.voice.bangla_error = Some(e),
            }
        }
        let installed = self
            .voice
            .speech_install
            .as_ref()
            .and_then(|i| i.result.lock().ok().and_then(|mut g| g.take()));
        if let Some(result) = installed {
            self.voice.speech_install = None;
            match result {
                Ok(_) => self.speech.warm(),
                Err(e) => self.voice.speech_error = Some(e),
            }
        }
        let installed = self
            .voice
            .bangla_speech_install
            .as_ref()
            .and_then(|i| i.result.lock().ok().and_then(|mut g| g.take()));
        if let Some(result) = installed {
            self.voice.bangla_speech_install = None;
            match result {
                Ok(_) => self.speech.warm_bangla(),
                Err(e) => self.voice.bangla_speech_error = Some(e),
            }
        }
        if self.voice.parakeet_install.is_some()
            || self.voice.bangla_install.is_some()
            || self.voice.speech_install.is_some()
            || self.voice.bangla_speech_install.is_some()
        {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    /// The words are written down: fly them, stop the flight, or answer the hold.
    fn heard_words(&mut self, ctx: &egui::Context, purpose: Purpose, text: String) {
        let now = ctx.input(|i| i.time);
        let send = std::mem::take(&mut self.voice.send_after);
        match purpose {
            Purpose::Barge => {
                self.voice.reply = Some((text.clone(), purpose, now));
                if self.flying() && says_no(&text) {
                    self.stop_flight();
                }
            }
            Purpose::Hold => {
                self.voice.reply = Some((text.clone(), purpose, now));
                // Voice can say no to a hold, never yes: approving takes a physical press.
                if self.hold.is_some() && says_no(&text) {
                    self.answer(crate::flight::HoldAnswer::Cancel);
                }
            }
            Purpose::Task | Purpose::Follow => {
                if self.flying() || self.hold.is_some() {
                    return;
                }
                let before = self.task.trim_end();
                self.task = if before.is_empty() {
                    text
                } else {
                    format!("{before} {text}")
                };
                self.typed = self.task.clone();
                self.recall = None;
                if send {
                    self.next_from_voice = true;
                    self.start(ctx);
                } else {
                    self.open_typing();
                }
            }
        }
    }
}

fn push_level(levels: &mut VecDeque<f32>, level: f32) {
    // A little smoothing so the bars move like a voice, not like noise.
    let prev = levels.back().copied().unwrap_or(0.0);
    levels.push_back(prev * 0.35 + level * 0.65);
    while levels.len() > BARS {
        levels.pop_front();
    }
}

#[cfg(test)]
mod tests {
    use super::{says_no, says_yes};

    #[test]
    fn no_and_stop_are_heard_in_both_languages() {
        assert!(says_no("Stop."));
        assert!(says_no("nie, przestań"));
        assert!(says_no("Anuluj to"));
        assert!(says_no("no thanks"));
        assert!(!says_no("Notepad is open"));
        assert!(!says_no("nieważne co, zapisz"));
        assert!(says_no("থামো"));
        assert!(says_no("না, বাতিল"));
        assert!(says_no("স্কিপ"));
        assert!(!says_no("ফাইলটি খোলো"));
    }

    #[test]
    fn yes_is_heard_but_never_more_than_a_hint() {
        assert!(says_yes("Tak, zapisz"));
        assert!(says_yes("okay"));
        assert!(!says_yes("taksówka"));
    }
}
