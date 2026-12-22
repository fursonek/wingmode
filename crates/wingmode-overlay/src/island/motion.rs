//! How the island moves: springs for its size, fades between states, words arriving, captions
//! lighting up, the progress ring, the tap when an action lands.

use super::size::AT_REST;
use super::{ALL_GROUP_COUNT, G_STEPS, IslandAnim, IslandView, REST, island_target};

/// Content fades: out fast, in a touch later, so the shape leads and the words follow.
const FADE_OUT: f32 = 0.16;
const FADE_IN: f32 = 0.32;
const FADE_IN_DELAY: f32 = 0.08;

/// A critically-underdamped spring: a little overshoot, then settles.
#[derive(Clone, Copy, Default)]
struct Spring {
    x: f32,
    v: f32,
}

impl Spring {
    fn step(&mut self, target: f32, dt: f32, stiffness: f32, damping: f32) {
        // A few substeps keep it stable at uneven frame times.
        let n = ((dt / 0.004).ceil() as usize).clamp(1, 12);
        let h = dt / n as f32;
        for _ in 0..n {
            let a = stiffness * (target - self.x) - damping * self.v;
            self.v += a * h;
            self.x += self.v * h;
        }
        if (target - self.x).abs() < 0.05 && self.v.abs() < 0.5 {
            self.x = target;
            self.v = 0.0;
        }
    }
    fn settled(&self, target: f32) -> bool {
        self.x == target && self.v == 0.0
    }
}

/// Clocks that turn a stream of states into motion.
#[derive(Default)]
pub struct Motion {
    w: Spring,
    h: Spring,
    gx: Spring,
    gy: Spring,
    level: f32,
    progress: f32,
    /// Bit index → (visible since, alpha now).
    group_since: [Option<f64>; ALL_GROUP_COUNT],
    ghost: Option<(IslandView, f64)>,
    words: Vec<(String, f64)>,
    /// The text being lit word by word (caption, question or message) and since when.
    lit_text: String,
    lit_since: f64,
    step: String,
    step_prev: Option<String>,
    step_since: f64,
    actions: u32,
    tap_at: Option<f64>,
    result_key: String,
    result_since: f64,
    follow_since: Option<f64>,
    /// The time of the last call, in seconds. Whoever draws keeps the clock, so a film or a
    /// test can run the same motion at its own pace.
    now: f64,
    initialized: bool,
}

impl Motion {
    /// A new state arrived: note what changed (new view, new words, new step, an action).
    pub fn observe(
        &mut self,
        now: f64,
        prev: Option<&IslandView>,
        view: &IslandView,
        expanded: bool,
    ) {
        let kind_changed =
            prev.is_none_or(|p| std::mem::discriminant(p) != std::mem::discriminant(view));
        if kind_changed && let Some(p) = prev {
            self.ghost = Some((p.clone(), now));
        }
        let groups = view.groups(expanded);
        for (i, since) in self.group_since.iter_mut().enumerate() {
            let on = groups & (1 << i) != 0;
            match (on, since.is_some()) {
                (true, false) => *since = Some(now),
                (false, true) => *since = None,
                _ => {}
            }
        }
        // Transcript: words that stay keep their clock, new or changed ones start theirs.
        if let IslandView::Listen { said, .. } = view {
            let new: Vec<&str> = said.split_whitespace().collect();
            let keep = self
                .words
                .iter()
                .zip(&new)
                .take_while(|((a, _), b)| a == *b)
                .count();
            self.words.truncate(keep);
            for w in &new[keep..] {
                self.words.push(((*w).to_string(), now));
            }
        } else {
            self.words.clear();
        }
        let lit = match view {
            IslandView::Fly {
                caption: Some(c), ..
            } => c.text.as_str(),
            IslandView::Hold { question, .. } => question.as_str(),
            IslandView::Result { message, .. } => message.as_str(),
            _ => "",
        };
        if lit != self.lit_text {
            self.lit_text = lit.to_string();
            self.lit_since = now;
        }
        if let IslandView::Fly { step, actions, .. } = view {
            if *step != self.step {
                self.step_prev = (!self.step.is_empty()).then(|| std::mem::take(&mut self.step));
                self.step = step.clone();
                self.step_since = now;
            }
            if *actions > self.actions {
                self.tap_at = Some(now);
            }
            self.actions = *actions;
        } else {
            self.step.clear();
            self.step_prev = None;
            self.actions = 0;
        }
        if let IslandView::Result {
            message, follow, ..
        } = view
        {
            if *message != self.result_key {
                self.result_key = message.clone();
                self.result_since = now;
                self.follow_since = None;
            }
            match (follow.is_some(), self.follow_since.is_some()) {
                (true, false) => self.follow_since = Some(now),
                (false, true) => self.follow_since = None,
                _ => {}
            }
        } else {
            self.result_key.clear();
            self.follow_since = None;
        }
        if !self.initialized {
            // It grows out of the resting mark.
            self.w.x = REST;
            self.h.x = REST;
            (self.gx.x, self.gy.x) = AT_REST;
            self.now = now;
            self.initialized = true;
        }
    }

    /// Advance the clocks to now; true while anything still moves.
    pub fn tick(&mut self, now: f64, view: &IslandView, expanded: bool, animate: bool) -> bool {
        let dt = ((now - self.now) as f32).clamp(0.0, 0.05);
        self.now = now;
        let (tw, th, (tgx, tgy)) = island_target(view, expanded);
        if animate {
            // Size: lively, with a little overshoot. The mark's position: a touch calmer.
            self.w.step(tw, dt, 260.0, 21.0);
            self.h.step(th, dt, 260.0, 21.0);
            self.gx.step(tgx, dt, 300.0, 26.0);
            self.gy.step(tgy, dt, 300.0, 26.0);
        } else {
            self.w = Spring { x: tw, v: 0.0 };
            self.h = Spring { x: th, v: 0.0 };
            self.gx = Spring { x: tgx, v: 0.0 };
            self.gy = Spring { x: tgy, v: 0.0 };
        }
        let speaking = match view {
            IslandView::Fly { speaking, .. }
            | IslandView::Hold { speaking, .. }
            | IslandView::Result { speaking, .. } => *speaking,
            _ => false,
        };
        let t = now as f32;
        let target_level = match view {
            IslandView::Listen { level, .. } => *level,
            IslandView::Hold {
                listening: true,
                level,
                ..
            } => *level,
            IslandView::Result {
                follow: Some(f), ..
            } if f.listening => f.level,
            _ if speaking => 0.22 + 0.5 * ((t * 8.6).sin() * (t * 2.3 + 0.5).sin()).abs(),
            _ => 0.0,
        };
        let rate = if target_level > self.level { 22.0 } else { 7.0 };
        self.level += (target_level - self.level) * (1.0 - (-rate * dt).exp());
        let target_p = match view {
            IslandView::Fly { progress, .. } => *progress,
            IslandView::Hold { .. } => self.progress,
            _ => 0.0,
        };
        self.progress += (target_p - self.progress) * (1.0 - (-3.2 * dt).exp());
        if let Some((_, since)) = self.ghost
            && self.age(since) > FADE_OUT
        {
            self.ghost = None;
        }
        let springs_moving = !self.w.settled(tw)
            || !self.h.settled(th)
            || !self.gx.settled(tgx)
            || !self.gy.settled(tgy);
        let fading = self.ghost.is_some()
            || self
                .group_since
                .iter()
                .flatten()
                .any(|s| self.age(*s) < FADE_IN_DELAY + FADE_IN)
            || self.words.iter().any(|(_, at)| self.age(*at) < 0.5)
            || self.tap_at.is_some_and(|t| self.age(t) < 0.5)
            || self.age(self.step_since) < 0.6
            || self.age(self.lit_since) < lit_duration(&self.lit_text)
            || self.age(self.result_since) < 1.0
            || (self.progress - target_p).abs() > 0.002
            || self.level > 0.01;
        springs_moving || fading || view.lively()
    }

    fn age(&self, since: f64) -> f32 {
        (self.now - since) as f32
    }

    /// Whether the steps are open now.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) fn shows_steps(&self) -> bool {
        self.group_since[G_STEPS.trailing_zeros() as usize].is_some()
    }

    pub fn anim(&self, view: &IslandView, expanded: bool) -> IslandAnim {
        let mut group_alpha = [0.0; ALL_GROUP_COUNT];
        for (i, since) in self.group_since.iter().enumerate() {
            if let Some(s) = since {
                let t = (self.age(*s) - FADE_IN_DELAY) / FADE_IN;
                group_alpha[i] = 1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3);
            }
        }
        let follow_left = match (view, self.follow_since) {
            (
                IslandView::Result {
                    follow: Some(f), ..
                },
                Some(s),
            ) => 1.0 - self.age(s) / f.secs.max(0.1),
            _ => 0.0,
        };
        IslandAnim {
            w: self.w.x,
            h: self.h.x,
            mark: (self.gx.x, self.gy.x),
            level: self.level,
            progress: self.progress,
            tap_age: self.tap_at.map(|t| self.age(t)),
            step_prev: self.step_prev.clone(),
            step_age: self.age(self.step_since),
            word_ages: self.words.iter().map(|(_, at)| self.age(*at)).collect(),
            lit_clock: lit_words(&self.lit_text, self.age(self.lit_since)),
            follow_left,
            result_age: self.age(self.result_since),
            group_alpha,
            expanded,
        }
    }

    /// The view that is fading out, for [`IslandSnapshot::ghost`](super::IslandSnapshot).
    pub fn ghost_alpha(&self) -> Option<(&IslandView, f32)> {
        self.ghost
            .as_ref()
            .map(|(v, s)| (v, (1.0 - self.age(*s) / FADE_OUT).clamp(0.0, 1.0)))
    }
}

/// How long one word stays "being said" when lit by the clock (about a speaking pace).
fn word_secs(w: &str) -> f32 {
    0.15 + w.chars().count() as f32 * 0.028
}

fn lit_words(text: &str, elapsed: f32) -> usize {
    let mut t = 0.0;
    let mut n = 0;
    for w in text.split_whitespace() {
        t += word_secs(w);
        if t > elapsed + word_secs(w) {
            break;
        }
        n += 1;
    }
    n
}

fn lit_duration(text: &str) -> f32 {
    text.split_whitespace().map(word_secs).sum()
}

#[cfg(test)]
mod tests {
    use super::super::ListenLabel;
    use super::*;

    fn listen(said: &str) -> IslandView {
        IslandView::Listen {
            said: said.into(),
            tentative: 0,
            label: ListenLabel::Listening,
            level: 0.5,
        }
    }

    #[test]
    fn it_grows_from_the_mark_to_what_it_shows_and_comes_to_rest() {
        let (idle, notice) = (
            IslandView::Idle,
            IslandView::Notice {
                text: "Nothing heard".into(),
                tone: super::super::Tone::Ice,
            },
        );
        let mut m = Motion::default();
        m.observe(0.0, None, &idle, false);
        m.observe(0.0, Some(&idle), &notice, false);
        assert_eq!(m.anim(&notice, false).w, REST);
        // Whether anything moved in these sixtieths of a second.
        let moved = |m: &mut Motion, frames: std::ops::Range<u32>| {
            let mut moved = false;
            for f in frames {
                moved |= m.tick(f64::from(f) / 60.0, &notice, false, true);
            }
            moved
        };
        assert!(moved(&mut m, 1..30));
        moved(&mut m, 30..180);
        assert!(!moved(&mut m, 180..200), "it has come to rest");
        let a = m.anim(&notice, false);
        let (w, h, _) = island_target(&notice, false);
        assert_eq!((a.w, a.h), (w, h));
        assert!(a.group_alpha.contains(&1.0), "its words are fully there");
        assert!(m.ghost_alpha().is_none());
    }

    #[test]
    fn a_word_that_stays_keeps_its_age() {
        let mut m = Motion::default();
        let (one, two) = (listen("open"), listen("open notepad"));
        m.observe(0.0, None, &one, false);
        m.tick(0.5, &one, false, true);
        m.observe(0.5, Some(&one), &two, false);
        m.tick(0.7, &two, false, true);
        let ages = m.anim(&two, false).word_ages;
        assert!(
            (ages[0] - 0.7).abs() < 1e-4 && (ages[1] - 0.2).abs() < 1e-4,
            "{ages:?}"
        );
    }
}
