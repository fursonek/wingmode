//! Wingmode's voice: questions and results said out loud, on this computer.
//!
//! With the natural voice downloaded (Supertonic 3, English and Polish in one model) the text is
//! made into speech a sentence at a time: the first sentence plays while the next is made.
//! Bengali uses its own optional voice pack (no Windows Bangla voice needed). Without the natural
//! voice, English and Polish use Windows speech voices (SAPI) when installed for that language.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use wingmode_voice::indic_tts::IndicBanglaVoice;
use wingmode_voice::model::{self, BANGLA_VOICE, VOICE};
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

enum Cmd {
    Say(String, i32),
    /// Load the natural voice now, so the first sentence comes quickly.
    Warm,
    /// Load the Bengali voice now after it is downloaded.
    WarmBangla,
    /// Drop the Bengali voice so its folder can be removed.
    ForgetBangla(Sender<()>),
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

/// Real voices inside `indic-tiny-tts-bengali` (`bn_F` female, `bn_M` male).
pub const BANGLA_VOICE_NAMES: &[&str] = &["Female", "Male"];

pub fn bangla_voice_index(style: i32) -> i32 {
    style.clamp(0, BANGLA_VOICE_NAMES.len().saturating_sub(1) as i32)
}

/// Handle to the speech thread. Cheap to ask; it never blocks the UI.
pub struct Speech {
    tx: Option<Sender<Cmd>>,
    speaking: Arc<AtomicBool>,
    speaking_bangla: Arc<AtomicBool>,
    bangla_voice_idx: Arc<AtomicU32>,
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
        let speaking_bangla = Arc::new(AtomicBool::new(false));
        let bangla_voice_idx = Arc::new(AtomicU32::new(0));
        let word = Arc::new(AtomicU32::new(u32::MAX));
        let timeline = Arc::new(Mutex::new(Timeline::default()));
        let shared = Shared {
            speaking: speaking.clone(),
            speaking_bangla: speaking_bangla.clone(),
            bangla_voice_idx: bangla_voice_idx.clone(),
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
            speaking_bangla,
            bangla_voice_idx,
            word,
            timeline,
        }
    }

    /// Say `text` with the natural voice's `speaker` (0-9), cutting off whatever was being said.
    pub fn say(&self, text: &str, speaker: i32) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        if let Some(tx) = &self.tx {
            let is_bn = language(text) == "2117";
            self.speaking.store(true, Ordering::SeqCst);
            self.speaking_bangla.store(is_bn, Ordering::SeqCst);
            self.word.store(0, Ordering::SeqCst);
            let _ = tx.send(Cmd::Say(text.to_string(), speaker));
        }
    }

    /// Load the natural voice in the background (when something will be said soon).
    pub fn warm(&self) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(Cmd::Warm);
        }
    }

    /// Selects the Bengali voice (`0` = female, `1` = male).
    pub fn set_bangla_style(&self, style: i32) {
        self.bangla_voice_idx
            .store(bangla_voice_index(style) as u32, Ordering::Relaxed);
    }

    /// Load the Bengali voice in the background after download.
    pub fn warm_bangla(&self) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(Cmd::WarmBangla);
        }
    }

    /// Drop the loaded Bengali voice before removing its files.
    pub fn forget_bangla(&self) {
        if let Some(tx) = &self.tx {
            let (done_tx, done_rx) = mpsc::channel();
            if tx.send(Cmd::ForgetBangla(done_tx)).is_ok() {
                let _ = done_rx.recv_timeout(Duration::from_secs(2));
            }
        }
    }

    pub fn stop(&self) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(Cmd::Stop);
        }
        self.speaking.store(false, Ordering::SeqCst);
        self.speaking_bangla.store(false, Ordering::SeqCst);
    }

    pub fn speaking(&self) -> bool {
        self.speaking.load(Ordering::SeqCst)
    }

    pub fn speaking_bangla(&self) -> bool {
        self.speaking() && self.speaking_bangla.load(Ordering::SeqCst)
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
    speaking_bangla: Arc<AtomicBool>,
    bangla_voice_idx: Arc<AtomicU32>,
    word: Arc<AtomicU32>,
    timeline: Arc<Mutex<Timeline>>,
}

/// Polish, English or Bangla, from the text itself. Other languages fall back to English.
fn language(text: &str) -> &'static str {
    const PL_LETTERS: &str = "ąćęłńóśźżĄĆĘŁŃÓŚŹŻ";
    const PL_WORDS: [&str; 14] = [
        "jest", "się", "nie", "na", "do", "że", "to", "plik", "gotowe", "zapisz", "zapisać", "czy",
        "już", "jak",
    ];
    // Bengali script (U+0980-U+09FF): handled by BanglaVoice, not Windows SAPI.
    if text.chars().any(|c| ('\u{0980}'..='\u{09FF}').contains(&c)) {
        return "2117";
    }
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

/// The natural voice, loaded on first use. `None` when it is not downloaded (or broke).
fn natural(slot: &mut Option<Voice>, failed: &mut bool) -> bool {
    if slot.is_some() {
        return true;
    }
    if *failed {
        return false;
    }
    let Some(dir) = model::pack_installed(&VOICE) else {
        return false;
    };
    let t0 = Instant::now();
    match Voice::load(&dir) {
        Ok(v) => {
            tracing::info!("speech: natural voice loaded in {:?}", t0.elapsed());
            *slot = Some(v);
            true
        }
        Err(e) => {
            tracing::warn!("speech: {e}");
            *failed = true;
            false
        }
    }
}

/// The Bengali voice, loaded on first use. `false` when it is not downloaded (or broke).
fn bangla(slot: &mut Option<IndicBanglaVoice>, failed: &mut bool) -> bool {
    if slot.is_some() {
        return true;
    }
    if *failed {
        return false;
    }
    let Some(dir) = model::pack_installed(&BANGLA_VOICE) else {
        return false;
    };
    let t0 = Instant::now();
    match IndicBanglaVoice::load(&dir) {
        Ok(v) => {
            tracing::info!("speech: Bengali voice loaded in {:?}", t0.elapsed());
            *slot = Some(v);
            true
        }
        Err(e) => {
            tracing::warn!("speech: {e}");
            *failed = true;
            false
        }
    }
}

/// Says `text` a sentence at a time. Returns a command that arrived meanwhile and cut it off.
fn say_natural(
    voice: &Voice,
    text: &str,
    speaker: i32,
    rx: &Receiver<Cmd>,
    shared: &Shared,
) -> Option<Cmd> {
    let lang = if language(text) == "415" { "pl" } else { "en" };
    let style = Style {
        speaker: speaker.clamp(0, (voice.speakers() - 1).max(0)),
        ..Style::default()
    };
    shared.speaking_bangla.store(false, Ordering::SeqCst);
    say_sentences(text, rx, shared, |sentence| {
        voice.say(sentence, lang, style)
    })
}

/// Drops redundant parenthetical English repeats right after Bengali text (e.g.
/// `অ্যান্টিগ্রাভিটি (Antigravity)` -> `অ্যান্টিগ্রাভিটি`) and strips wrapping quotes that
/// cause TTS pauses (keeping apostrophes inside English contractions).
fn clean_for_bangla_speech(text: &str) -> String {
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

fn say_bangla(
    voice: &IndicBanglaVoice,
    text: &str,
    rx: &Receiver<Cmd>,
    shared: &Shared,
) -> Option<Cmd> {
    shared.speaking_bangla.store(true, Ordering::SeqCst);
    let bn_idx = shared.bangla_voice_idx.load(Ordering::Relaxed) as i32;
    let cleaned = clean_for_bangla_speech(text);
    let parts: Vec<(bool, String)> = tts::sentences(&cleaned)
        .into_iter()
        .map(|s| (true, s))
        .collect();
    if parts.is_empty() {
        shared.speaking.store(false, Ordering::SeqCst);
        shared.speaking_bangla.store(false, Ordering::SeqCst);
        return None;
    }
    // Single studio Bengali voice handles both Bengali and transliterated English words with
    // no speaker, pitch, or loudness jumps.
    say_parts(&parts, rx, shared, |_, piece| voice.say(piece, bn_idx, 1.0))
}

fn say_sentences(
    text: &str,
    rx: &Receiver<Cmd>,
    shared: &Shared,
    mut make: impl FnMut(&str) -> tts::Speech,
) -> Option<Cmd> {
    let parts: Vec<(bool, String)> = tts::sentences(text)
        .into_iter()
        .map(|s| (false, s))
        .collect();
    say_parts(&parts, rx, shared, |_, piece| make(piece))
}

enum PlayEnd {
    Done,
    Stopped,
    Next(Cmd),
}

fn say_parts(
    parts: &[(bool, String)],
    rx: &Receiver<Cmd>,
    shared: &Shared,
    make: impl FnMut(bool, &str) -> tts::Speech,
) -> Option<Cmd> {
    match say_parts_inner(parts, rx, shared, false, make) {
        PlayEnd::Next(cmd) => Some(cmd),
        PlayEnd::Done | PlayEnd::Stopped => None,
    }
}

fn say_parts_inner(
    parts: &[(bool, String)],
    rx: &Receiver<Cmd>,
    shared: &Shared,
    keep_flags: bool,
    mut make: impl FnMut(bool, &str) -> tts::Speech,
) -> PlayEnd {
    let player = match Player::start() {
        Ok(p) => p,
        Err(e) => {
            tracing::warn!("speech: {e}");
            if !keep_flags {
                shared.speaking.store(false, Ordering::SeqCst);
            }
            return PlayEnd::Done;
        }
    };
    shared.speaking.store(true, Ordering::SeqCst);
    *shared.timeline.lock().unwrap_or_else(|p| p.into_inner()) = Timeline {
        played: Some(player.counter()),
        segs: Vec::new(),
    };
    let end = |outcome: PlayEnd| {
        player.clear();
        *shared.timeline.lock().unwrap_or_else(|p| p.into_inner()) = Timeline::default();
        let clear = match &outcome {
            PlayEnd::Stopped => true,
            PlayEnd::Next(Cmd::Say(..)) => false,
            PlayEnd::Next(_) => true,
            PlayEnd::Done => !keep_flags,
        };
        // A new sentence or a following chunk keeps the flags up (no gap a listener could slip into).
        if clear {
            shared.speaking.store(false, Ordering::SeqCst);
            shared.speaking_bangla.store(false, Ordering::SeqCst);
            shared.word.store(u32::MAX, Ordering::SeqCst);
        }
        outcome
    };
    let mut queued = 0u64;
    let mut base = 0usize;
    for (is_bn, sentence) in parts {
        match rx.try_recv() {
            Ok(Cmd::Warm | Cmd::WarmBangla) | Err(TryRecvError::Empty) => {}
            Ok(Cmd::Stop) | Err(TryRecvError::Disconnected) => return end(PlayEnd::Stopped),
            Ok(cmd) => return end(PlayEnd::Next(cmd)),
        }
        let s = make(*is_bn, sentence);
        let frames = player.push(&s.samples, s.rate);
        let ends = word_ends(sentence);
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
            Ok(Cmd::Warm | Cmd::WarmBangla) | Err(RecvTimeoutError::Timeout) => {}
            Ok(Cmd::Stop) | Err(RecvTimeoutError::Disconnected) => return end(PlayEnd::Stopped),
            Ok(cmd) => return end(PlayEnd::Next(cmd)),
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
    end(PlayEnd::Done)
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
    let mut natural_voice: Option<Voice> = None;
    let mut natural_failed = false;
    let mut bangla_voice: Option<IndicBanglaVoice> = None;
    let mut bangla_failed = false;
    let mut pending: Option<Cmd> = None;
    loop {
        let cmd = match pending.take() {
            Some(c) => Ok(c),
            None => rx.recv_timeout(Duration::from_millis(40)),
        };
        match cmd {
            Ok(Cmd::Warm) => {
                natural(&mut natural_voice, &mut natural_failed);
            }
            Ok(Cmd::WarmBangla) => {
                bangla_failed = false;
                bangla(&mut bangla_voice, &mut bangla_failed);
            }
            Ok(Cmd::ForgetBangla(done)) => {
                bangla_voice = None;
                bangla_failed = false;
                let _ = done.send(());
            }
            Ok(Cmd::Say(text, speaker)) => {
                if let Some(s) = &mut sapi {
                    s.stop();
                }
                if language(&text) == "2117" {
                    if bangla(&mut bangla_voice, &mut bangla_failed)
                        && let Some(v) = &bangla_voice
                    {
                        pending = say_bangla(v, &text, &rx, &shared);
                    } else {
                        tracing::warn!("speech: Bengali voice is not downloaded");
                        shared.speaking.store(false, Ordering::SeqCst);
                        shared.speaking_bangla.store(false, Ordering::SeqCst);
                    }
                    continue;
                }
                shared.speaking_bangla.store(false, Ordering::SeqCst);
                if natural(&mut natural_voice, &mut natural_failed)
                    && let Some(v) = &natural_voice
                {
                    pending = say_natural(v, &text, speaker, &rx, &shared);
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
                shared.speaking_bangla.store(false, Ordering::SeqCst);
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
    fn bangla_is_recognised() {
        assert_eq!(language("ফাইলটি ডেস্কটপে সংরক্ষণ করা হয়েছে।"), "2117");
        assert_eq!(language("Done."), "409");
    }

    #[test]
    fn bangla_voice_index_clamps() {
        assert_eq!(bangla_voice_index(-3), 0);
        assert_eq!(bangla_voice_index(0), 0);
        assert_eq!(bangla_voice_index(1), 1);
        assert_eq!(bangla_voice_index(2), 1);
        assert_eq!(bangla_voice_index(9), 1);
    }

    #[test]
    fn clean_for_bangla_speech_strips_gloss_and_quotes() {
        let cleaned = clean_for_bangla_speech(
            "অ্যান্টিগ্রাভিটি (Antigravity) বর্তমানে 'Adding Bangla Voice To Wingmode' প্রজেক্টে কাজ করছে।",
        );
        assert_eq!(
            cleaned,
            "অ্যান্টিগ্রাভিটি বর্তমানে Adding Bangla Voice To Wingmode প্রজেক্টে কাজ করছে।"
        );
        assert_eq!(
            clean_for_bangla_speech("এটা don't worry কাজ করবে"),
            "এটা don't worry কাজ করবে"
        );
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
