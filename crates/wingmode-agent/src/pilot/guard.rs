//! Notices a flight that goes round in circles: the same actions again, two steps taking
//! turns, the same text typed over and over, looking without acting, scrolling a page that
//! has ended. It warns the model once, in words it can act on, then ends the flight.

use wingmode_core::Action;

use super::history::loose;

/// Typed text this long or longer counts towards [`RETYPE_WARN`] and [`RETYPE_LIMIT`].
const RETYPE_MIN_CHARS: usize = 8;
/// The same text typed this many times in a flight (with no sub-task done between): warn.
const RETYPE_WARN: u32 = 3;
/// ... and this many times: end the flight.
const RETYPE_LIMIT: u32 = 5;
/// Steps in a row of only `look` that end the flight.
pub(super) const LOOK_LIMIT: u32 = 4;
/// Replies in a row with nothing to run that end the flight.
const BAD_REPLY_LIMIT: u32 = 3;

#[derive(Debug, Default)]
pub(super) struct Guard {
    /// Input actions run this step and the two steps before.
    pub step_lines: Vec<String>,
    prev_lines: Vec<String>,
    prev_prev_lines: Vec<String>,
    repeats: u32,
    oscillations: u32,
    /// Text typed this flight and how many times.
    typed: Vec<(String, u32)>,
    /// The most times one text was typed, when it reached [`RETYPE_WARN`] this step.
    retyped: Option<u32>,
    /// Steps in a row that only looked.
    look_streak: u32,
    /// This step only looked (no input action).
    pub looked: bool,
    /// Something besides wp and say happened this step.
    pub acted: bool,
    scroll_unchanged: u32,
    unchanged_streak: u32,
    bad_replies: u32,
}

impl Guard {
    pub fn new() -> Self {
        Self {
            // Nothing to complain about before the first step.
            acted: true,
            ..Self::default()
        }
    }

    /// Records an action that ran this step.
    pub fn did(&mut self, a: &Action) {
        self.step_lines.push(a.to_string());
        let Action::Type { text, .. } = a else { return };
        let key = text.trim().to_lowercase();
        if key.chars().count() < RETYPE_MIN_CHARS {
            return;
        }
        let n = match self.typed.iter_mut().find(|(t, _)| *t == key) {
            Some((_, n)) => {
                *n += 1;
                *n
            }
            None => {
                self.typed.push((key, 1));
                1
            }
        };
        if n >= RETYPE_WARN {
            self.retyped = Some(self.retyped.unwrap_or(0).max(n));
        }
    }

    /// Records a change to the sub-task list. Progress on the list tells a repeated per-item
    /// routine from a loop.
    pub fn progressed(&mut self, line: String, finished_one: bool) {
        self.acted = true;
        self.step_lines.push(line);
        if finished_one {
            // A per-item routine types the same text once per item.
            self.typed.clear();
        }
    }

    /// The reply had nothing to run. Returns `false` when that happened too often.
    pub fn bad_reply(&mut self) -> bool {
        self.bad_replies += 1;
        // The note about it says enough: "did nothing" would say it twice.
        self.acted = true;
        self.bad_replies < BAD_REPLY_LIMIT
    }

    pub fn good_reply(&mut self) {
        self.bad_replies = 0;
    }

    /// Between two steps: warns the model through `history`, or says why the flight ends.
    pub fn between_steps(&mut self, history: &mut Vec<String>) -> Option<&'static str> {
        // Nearly the same counts as the same: a click a few pixels over, delete for backspace.
        let lines: Vec<String> = std::mem::take(&mut self.step_lines)
            .iter()
            .map(|l| loose(l))
            .collect();
        // The same text typed again and again: the field is not taking it as the model thinks.
        if let Some(n) = self.retyped.take() {
            if n >= RETYPE_LIMIT {
                return Some(
                    "Stopped: typed the same text over and over without the field taking it.",
                );
            }
            history.push(format!(
                "(you have typed the same text {n} times. The field is not ending up as you expect: it may add text of its own (a fixed prefix such as \"I will\" drawn beside the input, a suffix, autocomplete) or cut it at a length limit. Do not type it again: read the field's real value first (its value in the tree, or look), then fix only the difference, or move on if it is already right. Typing it again will end the flight)"
            ));
        }
        let only_scrolls = !lines.is_empty() && lines.iter().all(|l| l.starts_with("scroll"));
        if !lines.is_empty() && !only_scrolls && lines == self.prev_lines {
            self.repeats += 1;
            if self.repeats >= 2 {
                return Some(
                    "Stopped: the same actions three times in a row did not get anywhere.",
                );
            }
            history.push(
                "(you did exactly the same actions as the step before: they did not do what you expected. Do something different, or say what is blocking you. The same actions again will end the flight)".into(),
            );
        } else if !lines.is_empty()
            && !only_scrolls
            && !self.prev_prev_lines.is_empty()
            && lines == self.prev_prev_lines
            && lines != self.prev_lines
        {
            self.oscillations += 1;
            self.repeats = 0;
            if self.oscillations >= 2 {
                return Some("Stopped: actions kept looping between the same two steps.");
            }
            history.push(
                "(you are alternating between the same two sets of actions without finishing. Break the cycle: use look, a different control, or say what is blocking you)".into(),
            );
        } else if !lines.is_empty() {
            self.repeats = 0;
            if !only_scrolls {
                self.oscillations = 0;
            }
        }
        // Looking again and again without acting: the screenshot is all there is to see.
        if std::mem::take(&mut self.looked) && lines.is_empty() {
            self.look_streak += 1;
            if self.look_streak >= LOOK_LIMIT {
                return Some("Stopped: kept looking at the screen without finding a way forward.");
            }
            if self.look_streak >= 2 {
                history.push(format!(
                    "(you looked {} times in a row without acting. The screenshot attached now is all there is to see, and it is not in the tree: if what you need is in the screenshot, click it with @x,y; if it is not, say what is missing or try another way, such as the search box or a keyboard shortcut. Looking again will end the flight)",
                    self.look_streak
                ));
            }
        } else if !lines.is_empty() {
            self.look_streak = 0;
        }
        if !lines.is_empty() {
            self.prev_prev_lines = std::mem::take(&mut self.prev_lines);
            self.prev_lines = lines;
        }
        // A step of only wp lines is a model treading water: say so, so it acts.
        if !std::mem::replace(&mut self.acted, false) {
            history
                .push("(the last reply did nothing: act, look, note what you see, or done)".into());
        }
        None
    }

    /// After the screen settled: tells the model about actions that changed nothing, so it
    /// adapts instead of assuming they worked. `None` unless the flight should end.
    pub fn after_settle(
        &mut self,
        changed: bool,
        history: &mut Vec<String>,
    ) -> Option<&'static str> {
        if self.step_lines.is_empty() {
            return None;
        }
        if changed {
            self.unchanged_streak = 0;
            self.scroll_unchanged = 0;
            return None;
        }
        if self.step_lines.iter().all(|l| l.starts_with("scroll")) {
            self.scroll_unchanged += 1;
            if self.scroll_unchanged >= 3 {
                return Some("Stopped: scrolling did not move the screen three times in a row.");
            }
            if self.scroll_unchanged == 2 {
                history.push(
                    "(scrolling did not change the screen — you may be at the end of the page; stop scrolling and use note, look, or done)".into(),
                );
            }
        } else {
            self.unchanged_streak += 1;
            self.scroll_unchanged = 0;
            if self.unchanged_streak == 1 {
                history.push(
                    "(no visual change detected after your last actions — if you expected a UI change, try look, a keyboard shortcut, or a different control)".into(),
                );
            }
        }
        None
    }
}
