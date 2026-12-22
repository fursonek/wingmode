//! End-of-speech detection: notice when the person has stopped talking.
//!
//! Energy based and adaptive: it follows the room's noise floor, counts speech as audio well
//! above it, and calls the end after a pause once enough speech was heard. No model, no
//! download, a few operations per audio block.

/// Speech before the end can be called, so a click or a breath does not end it.
const MIN_SPEECH_MS: f32 = 250.0;
/// Quiet after speech that ends the utterance.
pub const END_SILENCE_MS: f32 = 900.0;
/// Steady low ambient noise (e.g. laptop fan) after speech ends the utterance early.
const NOISE_ESCAPE_MS: f32 = 1100.0;
/// Hum that has been steady this long counts as hum, not as a soft word.
const HUM_ESTABLISHED_MS: f32 = 300.0;
/// Maximum RMS allowed for steady-noise escape (avoids cutting off soft speech).
const NOISE_ESCAPE_MAX_RMS: f32 = 0.025;
/// Nothing said for this long: give up.
const NOTHING_MS: f32 = 8000.0;
/// Speech must be this many times louder than the noise floor...
const OVER_FLOOR: f32 = 3.0;
/// ...and at least this loud (RMS), so a silent room does not turn hiss into speech.
const MIN_LEVEL: f32 = 0.008;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Still listening.
    Listening,
    /// The person spoke and has now stopped.
    Ended,
    /// Nothing was said.
    Nothing,
}

#[derive(Debug, Clone)]
pub struct Endpoint {
    floor: Option<f32>,
    speech_ms: f32,
    quiet_ms: f32,
    steady_noise_ms: f32,
    prev_rms: f32,
    total_ms: f32,
}

impl Default for Endpoint {
    fn default() -> Self {
        Self::new()
    }
}

impl Endpoint {
    pub fn new() -> Self {
        Self {
            floor: None,
            speech_ms: 0.0,
            quiet_ms: 0.0,
            steady_noise_ms: 0.0,
            prev_rms: 0.0,
            total_ms: 0.0,
        }
    }

    /// Whether speech has been heard yet.
    pub fn heard(&self) -> bool {
        self.speech_ms >= MIN_SPEECH_MS
    }

    /// Feed one block of audio: its RMS and its length.
    pub fn feed(&mut self, rms: f32, ms: f32) -> State {
        self.total_ms += ms;
        let floor = *self.floor.get_or_insert(rms);
        let voiced = rms > (floor * OVER_FLOOR).max(MIN_LEVEL);
        // The floor drops quickly to quiet and creeps up slowly, so speech does not raise it.
        let next = if rms < floor {
            floor + (rms - floor) * 0.3
        } else if voiced {
            floor + (rms - floor) * 0.0005
        } else {
            floor + (rms - floor) * 0.02
        };
        self.floor = Some(next.max(1e-5));
        if voiced {
            self.speech_ms += ms;
            self.quiet_ms = 0.0;
            // Track flat low-energy fan/room hum that hovers slightly above the adaptive floor.
            let steady = rms <= NOISE_ESCAPE_MAX_RMS && (rms - self.prev_rms).abs() <= rms * 0.25;
            if self.heard() && steady {
                self.steady_noise_ms += ms;
            } else {
                self.steady_noise_ms = 0.0;
            }
        } else {
            self.quiet_ms += ms;
            // Once steady fan noise is established, dipping below the adaptive floor is
            // quieter still: keep the escape timer. A soft word's flat tail is not hum yet.
            if self.steady_noise_ms >= HUM_ESTABLISHED_MS {
                self.steady_noise_ms += ms;
            }
        }
        self.prev_rms = rms;
        if self.heard()
            && (self.quiet_ms >= END_SILENCE_MS || self.steady_noise_ms >= NOISE_ESCAPE_MS)
        {
            State::Ended
        } else if !self.heard() && self.total_ms >= NOTHING_MS {
            State::Nothing
        } else {
            State::Listening
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(e: &mut Endpoint, rms: f32, ms: u32) -> State {
        let mut s = State::Listening;
        for _ in 0..ms / 10 {
            s = e.feed(rms, 10.0);
        }
        s
    }

    #[test]
    fn speech_then_a_pause_ends_it() {
        let mut e = Endpoint::new();
        assert_eq!(run(&mut e, 0.002, 500), State::Listening); // room noise
        assert_eq!(run(&mut e, 0.08, 1200), State::Listening); // talking
        assert_eq!(run(&mut e, 0.003, 300), State::Listening); // a short pause between words
        assert_eq!(run(&mut e, 0.06, 600), State::Listening);
        assert_eq!(run(&mut e, 0.002, 950), State::Ended);
    }

    #[test]
    fn a_click_is_not_speech() {
        let mut e = Endpoint::new();
        run(&mut e, 0.002, 300);
        run(&mut e, 0.2, 50);
        assert_eq!(run(&mut e, 0.002, 2000), State::Listening);
        assert!(!e.heard());
    }

    #[test]
    fn silence_gives_up() {
        let mut e = Endpoint::new();
        assert_eq!(run(&mut e, 0.001, 8100), State::Nothing);
    }

    #[test]
    fn a_noisy_room_still_ends() {
        let mut e = Endpoint::new();
        run(&mut e, 0.02, 600); // a fan
        run(&mut e, 0.12, 1000);
        assert_eq!(run(&mut e, 0.02, 1000), State::Ended);
    }

    #[test]
    fn steady_fan_noise_after_speech_escapes_cleanly() {
        let mut e = Endpoint::new();
        assert_eq!(run(&mut e, 0.002, 400), State::Listening);
        assert_eq!(run(&mut e, 0.09, 600), State::Listening);
        // Steady low hum above the 3x floor triggers noise escape within ~1.1 s.
        assert_eq!(run(&mut e, 0.015, 1200), State::Ended);
    }

    #[test]
    fn a_soft_last_word_is_not_cut_short() {
        let mut e = Endpoint::new();
        run(&mut e, 0.002, 400);
        run(&mut e, 0.09, 600);
        // A quiet, flat final word, then a short pause: still the 900 ms rule, not hum.
        run(&mut e, 0.02, 200);
        assert_eq!(run(&mut e, 0.002, 750), State::Listening);
        assert_eq!(run(&mut e, 0.002, 200), State::Ended);
    }
}
