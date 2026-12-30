//! Wingmode's voice: questions and results said out loud, on this computer.
//!
//! With a natural voice downloaded (Supertonic 3, English and Polish in one model, or George,
//! English only) the text is made into speech a sentence at a time: the first sentence plays
//! while the next is made. What George cannot read, Supertonic does.
//! Without it, the Windows speech voices (SAPI) read it, and only when one is installed for the
//! text's language: an English voice reading Polish helps nobody.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use wingmode_voice::model::{self, KOKORO, VOICE};
use wingmode_voice::play::Player;
use wingmode_voice::tts::{self, Style, Voice};

use windows::Win32::Media::Speech::{
    ISpObjectToken, ISpObjectTokenCategory, ISpVoice, SPCAT_VOICES, SPF_ASYNC, SPF_IS_NOT_XML,
    SPF_PURGEBEFORESPEAK, SPVOICESTATUS, SpObjectTokenCategory, SpVoice,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::core::{HSTRING, PCWSTR};

/// The voice the person picked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    /// One of its speakers (0-9).
    Supertonic(i32),
    George,
}

enum Cmd {
    Say(String, Pick),
    /// Load the natural voice now, so the first sentence comes quickly.
    Warm(Pick),
    Stop,
}

/// Where each sentence of the natural voice sits in the played audio, to light its words.
#[derive(Default)]
struct Timeline {
    played: Option<Arc<AtomicU64>>,
    segs: Vec<Seg>,
}

struct Seg {
    /// First frame of the sentence, and its length, at the device rate.
    start: u64,
    frames: u64,
    /// Words before this sentence.
    base: usize,
    /// Where each word ends, as a fraction of the sentence.
    ends: Vec<f32>,
}

impl Timeline {
    fn word(&self) -> Option<usize> {
        let played = self.played.as_ref()?.load(Ordering::Relaxed);
        let seg = self.segs.iter().rev().find(|s| s.start <= played)?;
        let frac = (played - seg.start) as f32 / seg.frames.max(1) as f32;
        Some(seg.base + seg.ends.iter().filter(|e| **e <= frac).count())
    }
}

/// Handle to the speech thread. Cheap to ask; it never blocks the UI.
pub struct Speech {
    tx: Option<Sender<Cmd>>,
    speaking: Arc<AtomicBool>,
    /// Words of the current text already reached (`u32::MAX` while unknown), Windows voice.
    word: Arc<AtomicU32>,
    timeline: Arc<Mutex<Timeline>>,
}

impl Default for Speech {
    fn default() -> Self {
        Self::start()
    }
}

impl Speech {
    pub fn start() -> Self {
        let (tx, rx) = mpsc::channel();
        let speaking = Arc::new(AtomicBool::new(false));
        let word = Arc::new(AtomicU32::new(u32::MAX));
        let timeline = Arc::new(Mutex::new(Timeline::default()));
        let shared = Shared {
            speaking: speaking.clone(),
            word: word.clone(),
            timeline: timeline.clone(),
        };
        let ok = std::thread::Builder::new()
            .name("wingmode-speech".into())
            .spawn(move || run(rx, shared))
            .is_ok();
        Self {
            tx: ok.then_some(tx),
            speaking,
            word,
            timeline,
        }
    }

    /// Say `text` with the voice in `pick`, cutting off whatever was being said.
    pub fn say(&self, text: &str, pick: Pick) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        if let Some(tx) = &self.tx {
            self.speaking.store(true, Ordering::SeqCst);
            self.word.store(0, Ordering::SeqCst);
            let _ = tx.send(Cmd::Say(text.to_string(), pick));
        }
    }

    /// Load the natural voice in the background (when something will be said soon).
    pub fn warm(&self, pick: Pick) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(Cmd::Warm(pick));
        }
    }

    pub fn stop(&self) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(Cmd::Stop);
        }
        self.speaking.store(false, Ordering::SeqCst);
    }

    pub fn speaking(&self) -> bool {
        self.speaking.load(Ordering::SeqCst)
    }

    /// Words spoken so far, while speaking.
    pub fn words_done(&self) -> Option<usize> {
        if !self.speaking() {
            return None;
        }
        if let Some(w) = self
            .timeline
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .word()
        {
            return Some(w);
        }
        let w = self.word.load(Ordering::SeqCst);
        (w != u32::MAX).then_some(w as usize)
    }
}

struct Shared {
    speaking: Arc<AtomicBool>,
    word: Arc<AtomicU32>,
    timeline: Arc<Mutex<Timeline>>,
}

/// Polish or English, from the text itself. Other languages fall back to English.
fn language(text: &str) -> &'static str {
    const PL_LETTERS: &str = "ąćęłńóśźżĄĆĘŁŃÓŚŹŻ";
    const PL_WORDS: [&str; 14] = [
        "jest", "się", "nie", "na", "do", "że", "to", "plik", "gotowe", "zapisz", "zapisać", "czy",
        "już", "jak",
    ];
    let polish = text.chars().any(|c| PL_LETTERS.contains(c))
        || text
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| PL_WORDS.contains(&w.to_lowercase().as_str()))
            .count()
            >= 2;
    if polish { "415" } else { "409" }
}

/// The first installed voice for a language (`409` English, `415` Polish), by LCID.
fn voice_for(lang: &str) -> Option<ISpObjectToken> {
    // SAFETY: COM calls on this thread, initialised in `run`.
    unsafe {
        let cat: ISpObjectTokenCategory =
            CoCreateInstance(&SpObjectTokenCategory, None, CLSCTX_ALL).ok()?;
        cat.SetId(SPCAT_VOICES, false).ok()?;
        let want = HSTRING::from(format!("Language={lang}"));
        let tokens = cat.EnumTokens(PCWSTR(want.as_ptr()), PCWSTR::null()).ok()?;
        let mut n = 0u32;
        tokens.GetCount(&mut n).ok()?;
        if n == 0 {
            return None;
        }
        tokens.Item(0).ok()
    }
}

/// Index of the word that starts at or before UTF-16 offset `pos` in `text`.
fn word_at(text: &str, pos: u32) -> u32 {
    let mut units = 0u32;
    let mut words = 0u32;
    let mut in_word = false;
    for c in text.chars() {
        let alnum = !c.is_whitespace();
        if alnum && !in_word {
            if units > pos {
                break;
            }
            words += 1;
        }
        in_word = alnum;
        units += c.len_utf16() as u32;
    }
    words.saturating_sub(1)
}

/// The Windows voice, created on first use (COM on this thread).
struct Sapi {
    voice: ISpVoice,
    voices: Vec<(&'static str, Option<ISpObjectToken>)>,
    current: String,
    started: Option<Instant>,
}

impl Sapi {
    fn new() -> Option<Self> {
        // SAFETY: COM was initialised on this thread in `run`.
        let voice: ISpVoice = unsafe { CoCreateInstance(&SpVoice, None, CLSCTX_ALL) }.ok()?;
        // SAFETY: as above.
        let _ = unsafe { voice.SetRate(1) };
        Some(Self {
            voice,
            voices: Vec::new(),
            current: String::new(),
            started: None,
        })
    }

    fn say(&mut self, text: String, shared: &Shared) {
        let lang = language(&text);
        let token = match self.voices.iter().find(|(l, _)| *l == lang) {
            Some((_, t)) => t.clone(),
            None => {
                let t = voice_for(lang);
                self.voices.push((lang, t.clone()));
                t
            }
        };
        let Some(t) = token else {
            tracing::info!("speech: no voice installed for language {lang}");
            shared.speaking.store(false, Ordering::SeqCst);
            return;
        };
        let wide = HSTRING::from(text.as_str());
        let flags = (SPF_ASYNC.0 | SPF_PURGEBEFORESPEAK.0 | SPF_IS_NOT_XML.0) as u32;
        // SAFETY: COM calls on this thread.
        let ok = unsafe {
            let _ = self.voice.SetVoice(&t);
            self.voice.Speak(PCWSTR(wide.as_ptr()), flags, None).is_ok()
        };
        if ok {
            self.current = text;
            self.started = Some(Instant::now());
            shared.word.store(0, Ordering::SeqCst);
        } else {
            shared.speaking.store(false, Ordering::SeqCst);
        }
    }

    fn stop(&mut self) {
        if self.started.take().is_some() {
            let flags = (SPF_ASYNC.0 | SPF_PURGEBEFORESPEAK.0) as u32;
            // SAFETY: COM call on this thread.
            let _ = unsafe { self.voice.Speak(PCWSTR::null(), flags, None) };
        }
    }

    fn poll(&mut self, shared: &Shared) {
        let Some(at) = self.started else { return };
        let mut st = SPVOICESTATUS::default();
        // SAFETY: COM call on this thread.
        if unsafe { self.voice.GetStatus(&mut st, std::ptr::null_mut()) }.is_err() {
            return;
        }
        const SPRS_DONE: u32 = 1;
        const SPRS_IS_SPEAKING: u32 = 2;
        if st.dwRunningState & SPRS_IS_SPEAKING != 0 {
            shared
                .word
                .store(word_at(&self.current, st.ulInputWordPos), Ordering::SeqCst);
        }
        // Done once it has run (or never started within a second).
        let done = st.dwRunningState & SPRS_DONE != 0 && at.elapsed() > Duration::from_millis(150);
        if done || (st.dwRunningState == 0 && at.elapsed() > Duration::from_secs(1)) {
            self.started = None;
            shared.speaking.store(false, Ordering::SeqCst);
            shared.word.store(u32::MAX, Ordering::SeqCst);
        }
    }
}

/// A natural voice, loaded on first use.
#[derive(Default)]
struct Natural {
    voice: Option<Voice>,
    failed: bool,
}

impl Natural {
    /// `None` when it is not downloaded (or broke).
    fn get(
        &mut self,
        pack: &model::Pack,
        load: fn(&Path) -> wingmode_voice::Result<Voice>,
    ) -> Option<&Voice> {
        if self.voice.is_none() && !self.failed {
            let dir = model::pack_installed(pack)?;
            let t0 = Instant::now();
            match load(&dir) {
                Ok(v) => {
                    tracing::info!("speech: {} loaded in {:?}", pack.name, t0.elapsed());
                    self.voice = Some(v);
                }
                Err(e) => {
                    tracing::warn!("speech: {e}");
                    self.failed = true;
                }
            }
        }
        self.voice.as_ref()
    }
}

/// Text George can read: English, in Latin letters.
fn george_reads(text: &str) -> bool {
    language(text) == "409" && text.chars().all(|c| !c.is_alphabetic() || c < '\u{250}')
}

/// Says `text` a sentence at a time. Returns a command that arrived meanwhile and cut it off.
fn say_natural(
    voice: &Voice,
    text: &str,
    pick: Pick,
    rx: &Receiver<Cmd>,
    shared: &Shared,
) -> Option<Cmd> {
    let player = match Player::start() {
        Ok(p) => p,
        Err(e) => {
            tracing::warn!("speech: {e}");
            shared.speaking.store(false, Ordering::SeqCst);
            return None;
        }
    };
    let lang = if language(text) == "415" { "pl" } else { "en" };
    let speaker = match pick {
        Pick::Supertonic(n) => n,
        Pick::George => Style::default().speaker,
    };
    let style = Style {
        speaker: speaker.clamp(0, (voice.speakers() - 1).max(0)),
        ..Style::default()
    };
    shared.speaking.store(true, Ordering::SeqCst);
    *shared.timeline.lock().unwrap_or_else(|p| p.into_inner()) = Timeline {
        played: Some(player.counter()),
        segs: Vec::new(),
    };
    let end = |cut: Option<Cmd>| {
        player.clear();
        *shared.timeline.lock().unwrap_or_else(|p| p.into_inner()) = Timeline::default();
        // A new sentence to say keeps the flag up (no gap a listener could slip into).
        if !matches!(cut, Some(Cmd::Say(..))) {
            shared.speaking.store(false, Ordering::SeqCst);
            shared.word.store(u32::MAX, Ordering::SeqCst);
        }
        cut
    };
    let mut queued = 0u64;
    let mut base = 0usize;
    for sentence in tts::sentences(text) {
        match rx.try_recv() {
            Ok(Cmd::Warm(_)) | Err(TryRecvError::Empty) => {}
            Ok(Cmd::Stop) | Err(TryRecvError::Disconnected) => return end(None),
            Ok(cmd) => return end(Some(cmd)),
        }
        let s = voice.say(&sentence, lang, style);
        let frames = player.push(&s.samples, s.rate);
        let ends = word_ends(&sentence);
        let words = ends.len();
        shared
            .timeline
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .segs
            .push(Seg {
                start: queued,
                frames,
                base,
                ends,
            });
        queued += frames;
        base += words;
    }
    // Let it finish playing.
    let mut idle_since: Option<Instant> = None;
    while player.played() < queued {
        match rx.recv_timeout(Duration::from_millis(30)) {
            Ok(Cmd::Warm(_)) | Err(RecvTimeoutError::Timeout) => {}
            Ok(Cmd::Stop) | Err(RecvTimeoutError::Disconnected) => return end(None),
            Ok(cmd) => return end(Some(cmd)),
        }
        // The device stopped taking audio (unplugged): do not wait forever.
        if player.pending() == 0 {
            let since = *idle_since.get_or_insert_with(Instant::now);
            if since.elapsed() > Duration::from_millis(500) {
                break;
            }
        }
    }
    // The last frames are in the device buffer: give them a moment.
    std::thread::sleep(Duration::from_millis(120));
    end(None)
}

/// Where each word of `sentence` ends, as a fraction of it (by letters, plus a beat between).
fn word_ends(sentence: &str) -> Vec<f32> {
    let weights: Vec<f32> = sentence
        .split_whitespace()
        .map(|w| w.chars().count() as f32 + 1.5)
        .collect();
    let total: f32 = weights.iter().sum::<f32>().max(1.0);
    let mut acc = 0.0;
    weights
        .iter()
        .map(|w| {
            acc += w;
            acc / total
        })
        .collect()
}

fn run(rx: Receiver<Cmd>, shared: Shared) {
    // SAFETY: this thread owns its COM apartment; everything COM ends with it.
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let mut sapi: Option<Sapi> = None;
    let (mut supertonic, mut george) = (Natural::default(), Natural::default());
    let mut pending: Option<Cmd> = None;
    loop {
        let cmd = match pending.take() {
            Some(c) => Ok(c),
            None => rx.recv_timeout(Duration::from_millis(40)),
        };
        match cmd {
            Ok(Cmd::Warm(Pick::George)) => {
                george.get(&KOKORO, Voice::george);
            }
            Ok(Cmd::Warm(Pick::Supertonic(_))) => {
                supertonic.get(&VOICE, Voice::load);
            }
            Ok(Cmd::Say(text, pick)) => {
                if let Some(s) = &mut sapi {
                    s.stop();
                }
                let voice = (pick == Pick::George && george_reads(&text))
                    .then(|| george.get(&KOKORO, Voice::george))
                    .flatten()
                    .or_else(|| supertonic.get(&VOICE, Voice::load));
                if let Some(v) = voice {
                    pending = say_natural(v, &text, pick, &rx, &shared);
                    continue;
                }
                if sapi.is_none() && com {
                    sapi = Sapi::new();
                }
                match &mut sapi {
                    Some(s) => s.say(text, &shared),
                    None => shared.speaking.store(false, Ordering::SeqCst),
                }
            }
            Ok(Cmd::Stop) => {
                if let Some(s) = &mut sapi {
                    s.stop();
                }
                shared.speaking.store(false, Ordering::SeqCst);
                shared.word.store(u32::MAX, Ordering::SeqCst);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if let Some(s) = &mut sapi {
            s.poll(&shared);
        }
    }
    drop(sapi);
    if com {
        // SAFETY: paired with the successful CoInitializeEx above.
        unsafe { CoUninitialize() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polish_is_recognised() {
        assert_eq!(language("Zapisałem listę na pulpicie."), "415");
        assert_eq!(language("Your list is on the Desktop."), "409");
        assert_eq!(language("to jest gotowe"), "415");
    }

    #[test]
    fn george_reads_english_only() {
        assert!(george_reads("Send this to José for $5?"));
        assert!(!george_reads("Zapisałem listę na pulpicie."));
        assert!(!george_reads("Файл сохранён."));
    }

    #[test]
    fn words_light_in_order_through_the_sentences() {
        let ends = word_ends("Saved it.");
        assert_eq!(ends.len(), 2);
        assert!((ends[1] - 1.0).abs() < 1e-6);
        let played = Arc::new(AtomicU64::new(0));
        let t = Timeline {
            played: Some(played.clone()),
            segs: vec![
                Seg {
                    start: 0,
                    frames: 100,
                    base: 0,
                    ends: ends.clone(),
                },
                Seg {
                    start: 100,
                    frames: 100,
                    base: 2,
                    ends,
                },
            ],
        };
        assert_eq!(t.word(), Some(0));
        played.store(100, Ordering::Relaxed);
        assert_eq!(t.word(), Some(2));
        played.store(199, Ordering::Relaxed);
        assert_eq!(t.word(), Some(3));
    }

    #[test]
    fn word_index_follows_utf16_offsets() {
        let t = "Save it to the Desktop?";
        assert_eq!(word_at(t, 0), 0);
        assert_eq!(word_at(t, 5), 1);
        assert_eq!(word_at(t, 15), 4);
        assert_eq!(word_at("Zażółć gęślą", 7), 1);
    }
}
