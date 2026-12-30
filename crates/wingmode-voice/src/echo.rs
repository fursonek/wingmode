//! Takes Wingmode's own voice out of what the microphone hears, so "Hey Wingmode" is heard over
//! an answer being read out. The player notes down what it plays; a filter learns how that
//! arrives at the microphone (a Kalman filter in the frequency domain) and subtracts it.

use std::collections::VecDeque;
use std::f32::consts::PI;
use std::ops::{Add, Mul};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// What the speakers were given lately.
struct Played {
    /// Which player: a new one begins a new count.
    player: u64,
    rate: u32,
    samples: VecDeque<f32>,
    /// How many came before `samples`.
    before: u64,
    /// When the device last asked for more, and the count at that moment.
    asked: Option<(Instant, u64)>,
}

static PLAYED: Mutex<Played> = Mutex::new(Played {
    player: 0,
    rate: 0,
    samples: VecDeque::new(),
    before: 0,
    asked: None,
});

fn played() -> MutexGuard<'static, Played> {
    PLAYED.lock().unwrap_or_else(|p| p.into_inner())
}

/// A player opens. Returns its number for [`note`].
pub fn open(rate: u32) -> u64 {
    let mut p = played();
    p.player += 1;
    p.rate = rate;
    p.samples.clear();
    // Two seconds and some: the audio thread must not wait for memory.
    p.samples.reserve(rate as usize * 3);
    p.before = 0;
    p.asked = None;
    p.player
}

/// `player` gives these samples to the speakers now.
pub fn note(player: u64, samples: impl Iterator<Item = f32>) {
    let mut p = played();
    if p.player != player {
        return;
    }
    let count = p.before + p.samples.len() as u64;
    p.asked = Some((Instant::now(), count));
    p.samples.extend(samples);
    let old = p.samples.len().saturating_sub(p.rate as usize * 2);
    p.samples.drain(..old);
    p.before += old as u64;
}

/// Microphone audio on its way to the wake word: a third of the rate, without our own voice.
pub struct Ear {
    rate: u32,
    mic: Third,
    active: Option<Active>,
}

struct Active {
    player: u64,
    /// The count of the played sample that goes with the next one from the microphone.
    next: i64,
    speaker: Third,
    canceller: Canceller,
}

impl Ear {
    pub fn new(rate: u32) -> Self {
        Self {
            rate,
            mic: Third::new(),
            active: None,
        }
    }

    /// Whether our own voice was being taken out just now.
    pub fn busy(&self) -> bool {
        self.active.is_some()
    }

    /// The newest `samples` of the microphone, and their new rate.
    pub fn hear(&mut self, samples: &[f32]) -> (u32, Vec<f32>) {
        if self.rate < 44_100 {
            // shortcut: no echo removal for headset microphones below 44.1 kHz; they do not hear
            // the speakers. Resample if one ever does.
            return (self.rate, samples.to_vec());
        }
        let mic = self.mic.push(samples);
        let own = self.played_with(samples.len());
        let out = match (&mut self.active, own) {
            (Some(a), Some(own)) => a.canceller.clean(&mic, &own),
            _ => mic,
        };
        (self.rate / 3, out)
    }

    /// What the speakers were given while the newest `n` samples were recorded.
    fn played_with(&mut self, n: usize) -> Option<Vec<f32>> {
        let p = played();
        let Some((at, count)) = p
            .asked
            .filter(|(at, _)| at.elapsed() < Duration::from_millis(500) && p.rate == self.rate)
        else {
            self.active = None;
            return None;
        };
        if self.active.as_ref().is_none_or(|a| a.player != p.player) {
            // Both clocks tick alike from here on. What is heard was always played before.
            let now = count as i64 + (at.elapsed().as_secs_f64() * f64::from(p.rate)) as i64;
            self.active = Some(Active {
                player: p.player,
                next: now - n as i64,
                // In step with the microphone's, which may be between two thirds.
                speaker: Third::in_step_with(&self.mic, n),
                canceller: Canceller::new(),
            });
        }
        let a = self.active.as_mut()?;
        let own: Vec<f32> = (a.next..a.next + n as i64)
            .map(|i| {
                usize::try_from(i - p.before as i64)
                    .ok()
                    .and_then(|i| p.samples.get(i).copied())
                    .unwrap_or(0.0)
            })
            .collect();
        a.next += n as i64;
        Some(a.speaker.push(&own))
    }
}

/// Every third sample, after a filter that keeps what lies above the new limit from folding back.
struct Third {
    weights: Vec<f32>,
    recent: Vec<f32>,
}

impl Third {
    const TAPS: usize = 63;

    fn new() -> Self {
        let mid = (Self::TAPS / 2) as f32;
        let weights: Vec<f32> = (0..Self::TAPS)
            .map(|i| {
                let d = i as f32 - mid;
                let x = PI * d * 0.9 / 3.0;
                let sinc = if d == 0.0 { 1.0 } else { x.sin() / x };
                sinc * (0.5 + 0.5 * (PI * d / (mid + 1.0)).cos())
            })
            .collect();
        let sum: f32 = weights.iter().sum();
        Self {
            weights: weights.iter().map(|w| w / sum).collect(),
            recent: vec![0.0; Self::TAPS - 1],
        }
    }

    /// One that gives as many samples as `other` did for its last `n`.
    fn in_step_with(other: &Self, n: usize) -> Self {
        // Up to two samples short of a window's worth: where in the three it stands.
        let short = (Self::TAPS - 1 - other.recent.len() + n) % 3;
        let mut new = Self::new();
        new.recent.truncate(Self::TAPS - 1 - short);
        new
    }

    fn push(&mut self, samples: &[f32]) -> Vec<f32> {
        self.recent.extend_from_slice(samples);
        let out: Vec<f32> = self
            .recent
            .windows(Self::TAPS)
            .step_by(3)
            .map(|w| w.iter().zip(&self.weights).map(|(a, b)| a * b).sum())
            .collect();
        self.recent.drain(..out.len() * 3);
        out
    }
}

/// New samples in a step, and the length of its transform.
const STEP: usize = 256;
const LEN: usize = 2 * STEP;
/// The echo may be this many steps long: a third of a second with the delay of the devices.
const PARTS: usize = 20;
/// How sure the filter stays of what it learned, from one step to the next.
const STAYS: f32 = 0.999 * 0.999;
/// The least noise it reckons with, as a share of the average. Of 0.05, 0.3 and 1 this did best:
/// a person's recorded "Hey Wingmode" was heard 11 times of 12 over an answer as loud as they
/// were, in a made room (once without any of this).
const FLOOR: f32 = 0.3;

#[derive(Clone, Copy, Default)]
struct Complex(f32, f32);

impl Complex {
    fn power(self) -> f32 {
        self.0 * self.0 + self.1 * self.1
    }
    fn conj(self) -> Self {
        Self(self.0, -self.1)
    }
    fn times(self, k: f32) -> Self {
        Self(self.0 * k, self.1 * k)
    }
}

impl Add for Complex {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        Self(self.0 + o.0, self.1 + o.1)
    }
}

impl Mul for Complex {
    type Output = Self;
    fn mul(self, o: Self) -> Self {
        Self(self.0 * o.0 - self.1 * o.1, self.0 * o.1 + self.1 * o.0)
    }
}

type Bins = [Complex; LEN];

struct Canceller {
    turns: Vec<Complex>,
    /// The newest two steps of what was played, and the transforms of the last ones.
    own: [f32; LEN],
    spectra: VecDeque<Bins>,
    filter: Vec<Bins>,
    /// How wrong each weight may still be.
    doubt: Vec<[f32; LEN]>,
    /// The power of what is not echo.
    rest: [f32; LEN],
    /// Less than a step, for the next time.
    mic_left: Vec<f32>,
    own_left: Vec<f32>,
}

impl Canceller {
    fn new() -> Self {
        Self {
            turns: (0..LEN / 2)
                .map(|i| {
                    let a = -2.0 * PI * i as f32 / LEN as f32;
                    Complex(a.cos(), a.sin())
                })
                .collect(),
            own: [0.0; LEN],
            spectra: vec![[Complex::default(); LEN]; PARTS].into(),
            filter: vec![[Complex::default(); LEN]; PARTS],
            doubt: vec![[0.1; LEN]; PARTS],
            rest: [0.0; LEN],
            mic_left: Vec::new(),
            own_left: Vec::new(),
        }
    }

    /// `mic` without the echo of `own`, which was played at the same time. Whole steps only.
    fn clean(&mut self, mic: &[f32], own: &[f32]) -> Vec<f32> {
        self.mic_left.extend_from_slice(mic);
        self.own_left.extend_from_slice(own);
        let steps = self.mic_left.len().min(self.own_left.len()) / STEP;
        let mic: Vec<f32> = self.mic_left.drain(..steps * STEP).collect();
        let own: Vec<f32> = self.own_left.drain(..steps * STEP).collect();
        mic.as_chunks::<STEP>()
            .0
            .iter()
            .zip(own.as_chunks::<STEP>().0)
            .flat_map(|(m, o)| self.step(m, o))
            .collect()
    }

    fn step(&mut self, mic: &[f32], own: &[f32]) -> Vec<f32> {
        self.own.copy_within(STEP.., 0);
        self.own[STEP..].copy_from_slice(own);
        let mut x = self.own.map(|s| Complex(s, 0.0));
        self.transform(&mut x);
        self.spectra.rotate_right(1);
        self.spectra[0] = x;

        let before = self.without_echo(mic);
        let mut error = [Complex::default(); LEN];
        for (e, b) in error[STEP..].iter_mut().zip(&before) {
            e.0 = *b;
        }
        self.transform(&mut error);
        // Pitches that nearly nothing was played at would otherwise throw the others off.
        let floor = FLOOR * error.iter().map(|e| e.power()).sum::<f32>() / LEN as f32;
        let mut total = [1e-9 + floor; LEN];
        for k in 0..LEN {
            self.rest[k] = 0.5 * self.rest[k] + 0.5 * error[k].power();
            total[k] += self.rest[k];
            for (x, d) in self.spectra.iter().zip(&self.doubt) {
                total[k] += 0.5 * d[k] * x[k].power();
            }
        }
        for p in 0..PARTS {
            let mut change = [Complex::default(); LEN];
            for k in 0..LEN {
                let x = self.spectra[p][k];
                let gain = self.doubt[p][k] / total[k];
                change[k] = (x.conj() * error[k]).times(gain);
                self.doubt[p][k] *= (1.0 - 0.5 * gain * x.power()).clamp(0.0, 1.0);
            }
            // A part of the filter is one step long: the second half is only wrap-around.
            self.back(&mut change);
            for c in &mut change[..STEP] {
                c.1 = 0.0;
            }
            change[STEP..].fill(Complex::default());
            self.transform(&mut change);
            for k in 0..LEN {
                let w = self.filter[p][k] + change[k];
                self.filter[p][k] = w;
                self.doubt[p][k] = STAYS * self.doubt[p][k] + (1.0 - STAYS) * w.power() + 1e-10;
            }
        }
        let after = self.without_echo(mic);
        let power = |s: &[f32]| s.iter().map(|x| x * x).sum::<f32>();
        // Never worse than doing nothing.
        if power(&after) <= power(mic) {
            after
        } else {
            mic.to_vec()
        }
    }

    fn without_echo(&self, mic: &[f32]) -> Vec<f32> {
        let mut echo = [Complex::default(); LEN];
        for (w, x) in self.filter.iter().zip(&self.spectra) {
            for k in 0..LEN {
                echo[k] = echo[k] + w[k] * x[k];
            }
        }
        self.back(&mut echo);
        mic.iter()
            .zip(&echo[STEP..])
            .map(|(m, e)| m - e.0)
            .collect()
    }

    /// The Fourier transform, in place.
    fn transform(&self, a: &mut Bins) {
        let bits = LEN.trailing_zeros();
        for i in 0..LEN {
            let j = i.reverse_bits() >> (usize::BITS - bits);
            if i < j {
                a.swap(i, j);
            }
        }
        let mut half = 1;
        while half < LEN {
            for block in a.chunks_exact_mut(2 * half) {
                let (low, high) = block.split_at_mut(half);
                for (i, (l, h)) in low.iter_mut().zip(high).enumerate() {
                    let t = *h * self.turns[i * (LEN / 2 / half)];
                    *h = *l + t.times(-1.0);
                    *l = *l + t;
                }
            }
            half *= 2;
        }
    }

    fn back(&self, a: &mut Bins) {
        *a = a.map(Complex::conj);
        self.transform(a);
        *a = a.map(|c| c.conj().times(1.0 / LEN as f32));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Noise that comes and goes, like syllables.
    fn voice(seed: u32, n: usize) -> Vec<f32> {
        let mut x = seed;
        let mut low = 0.0;
        (0..n)
            .map(|i| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                low = 0.8 * low + 0.2 * ((x >> 8) as f32 / 8_388_608.0 - 1.0);
                low * (i as f32 / 2_000.0).sin().max(0.0)
            })
            .collect()
    }

    fn power(s: &[f32]) -> f32 {
        s.iter().map(|x| x * x).sum::<f32>()
    }

    /// Late, twice reflected, as loud as the person: 16 kHz, 6 s, the person talks from 3 s on.
    #[test]
    fn the_echo_goes_and_the_person_stays() {
        let n = 96_000;
        let own = voice(7, n);
        let person: Vec<f32> = voice(99, n)
            .iter()
            .enumerate()
            .map(|(i, s)| if i < n / 2 { 0.0 } else { *s })
            .collect();
        let at = |i: usize, d: usize| i.checked_sub(d).map_or(0.0, |i| own[i]);
        let echo: Vec<f32> = (0..n)
            .map(|i| 0.7 * at(i, 900) + 0.4 * at(i, 1_500) - 0.2 * at(i, 2_800))
            .collect();
        let mic: Vec<f32> = echo.iter().zip(&person).map(|(a, b)| a + b).collect();
        let mut c = Canceller::new();
        // In uneven pieces, as the microphone gives them.
        let mut out = Vec::new();
        for (m, o) in mic.chunks(1_283).zip(own.chunks(1_283)) {
            out.extend(c.clean(m, o));
        }
        assert!(out.len() > n - STEP);
        let left = |from: usize, to: usize| {
            let l: Vec<f32> = (from..to).map(|i| out[i] - person[i]).collect();
            power(&l) / power(&echo[from..to])
        };
        assert!(
            left(32_000, 48_000) < 0.01,
            "alone: {}",
            left(32_000, 48_000)
        );
        assert!(left(56_000, 95_000) < 0.1, "both: {}", left(56_000, 95_000));
    }

    #[test]
    fn a_third_keeps_time_and_step() {
        let tone: Vec<f32> = (0..4_800).map(|i| (i as f32 * 0.05).sin()).collect();
        let whole = Third::new().push(&tone);
        assert_eq!(whole.len(), 1_600);
        let mut t = Third::new();
        let mut pieces = t.push(&tone[..1_000]);
        let left = t.push(&tone[1_000..1_777]);
        let mut late = Third::in_step_with(&t, 777);
        assert_eq!(late.push(&tone[1_000..1_777]).len(), left.len());
        pieces.extend(left);
        let more = t.push(&tone[1_777..]);
        assert_eq!(late.push(&tone[1_777..]).len(), more.len());
        pieces.extend(more);
        assert_eq!(pieces, whole);
    }

    /// The real path: a player's notes and a microphone that hears them later.
    #[test]
    fn the_ear_lines_up_with_the_player() {
        let rate = 48_000;
        let own = voice(5, rate as usize * 3);
        let mut x = 3u32;
        let hiss: Vec<f32> = (0..own.len())
            .map(|_| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                0.002 * ((x >> 8) as f32 / 8_388_608.0 - 1.0)
            })
            .collect();
        let id = open(rate);
        let mut ear = Ear::new(rate);
        ear.hear(&[0.0; 100]);
        let (mut mic_power, mut left) = (0.0, 0.0);
        let begin = Instant::now();
        let mut given = 0;
        let mut heard = 0;
        while given < own.len() {
            std::thread::sleep(Duration::from_millis(10));
            let due = (begin.elapsed().as_secs_f64() * f64::from(rate)) as usize;
            let due = due.min(own.len());
            note(id, own[given..due].iter().copied());
            given = due;
            // Heard 40 ms after it was given, over the hiss that every microphone has.
            let mic: Vec<f32> = (heard..due)
                .map(|i| hiss[i] + i.checked_sub(1_920).map_or(0.0, |i| own[i] * 0.5))
                .collect();
            heard = due;
            let (r, out) = ear.hear(&mic);
            assert_eq!(r, 16_000);
            assert!(ear.busy());
            if due > own.len() * 2 / 3 {
                mic_power += power(&mic) / 3.0;
                left += power(&out);
            }
        }
        assert!(left < mic_power * 0.1, "{left} of {mic_power}");
        std::thread::sleep(Duration::from_millis(600));
        ear.hear(&[0.0; 480]);
        assert!(!ear.busy());
    }
}
