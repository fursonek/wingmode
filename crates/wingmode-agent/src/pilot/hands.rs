//! The pilot's eyes and hands for a program that does its own planning (over MCP): it asks for
//! the view, sends action lines, and gets back what happened. Every line passes the same gate
//! as in a flight, and only the person at the computer can answer a hold.

use std::time::Instant;

use wingmode_core::{Action, Error, Injector, Result, ScreenSource, UiTree, windows_text};
use wingmode_models::parse_plan;
use wingmode_safety::Policy;

use super::cockpit::{Cockpit, Flow, Kept};
use super::look;
use super::seen::Seen;
use super::{FlightEvent, FlightOptions, Operator, Outcome, TierPolicy};

/// The most lines one call may run, so the person is never far from a pause.
const MAX_LINES: usize = 20;

/// What is on screen, for the planning program.
#[derive(Debug, Clone, Default)]
pub struct Sight {
    /// The window in front as a numbered list of controls, and the open windows.
    pub text: String,
    pub picture: Option<Picture>,
}

#[derive(Debug, Clone)]
pub struct Picture {
    pub jpeg: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// What came of a few action lines.
#[derive(Debug, Clone, Default)]
pub struct Acted {
    /// One line for each action: what ran, what did not, and why.
    pub notes: Vec<String>,
    /// Why it ended early: the person took the controls or said no at a hold.
    pub ended: Option<Outcome>,
}

/// One program's session at the controls.
pub struct Hands {
    opts: FlightOptions,
    /// What the program was last shown: its element ids and pixels mean this view.
    seen: Option<Seen>,
    /// What was typed and declared in the calls before: a line typed in one call and sent off
    /// in the next is still one line. Gone when a call was cut off part way, and what is not
    /// known counts as unseen.
    kept: Option<Kept>,
}

impl Hands {
    /// `opts` holds the person's rules; the task, the steps and the budget do not matter here.
    pub fn new(opts: FlightOptions) -> Self {
        Self {
            opts: FlightOptions { live: true, ..opts },
            seen: None,
            kept: None,
        }
    }

    /// Makes the last look `by` older than it is.
    #[cfg(test)]
    pub fn age(&mut self, by: std::time::Duration) {
        if let Some(s) = &mut self.seen {
            s.at -= by;
        }
    }

    /// Takes over rules the person changed since the last call.
    pub fn set_rules(&mut self, policy: Policy) {
        if let Some(k) = &mut self.kept {
            k.set_policy(policy.clone());
        }
        self.opts.policy = policy;
    }

    /// Forgets the view and what was typed, after the person had the controls: neither means
    /// anything any more.
    pub fn forget(&mut self) {
        self.seen = None;
        self.kept = None;
    }

    /// Looks at the window in front. The picture comes along when it is asked for, and when
    /// the window has no controls to list or the person chose screenshots only.
    pub async fn look<S, T, I, O>(
        &mut self,
        screen: &mut S,
        tree: &mut T,
        input: &mut I,
        op: &mut O,
        picture: bool,
    ) -> Result<Sight>
    where
        S: ScreenSource,
        T: UiTree,
        I: Injector,
        O: Operator,
    {
        let mut c = Cockpit::new(tree, input, op, &self.opts);
        let view = look::look(&mut c);
        let listed = self.opts.tier != TierPolicy::Pixels && !view.snap.elements.is_empty();
        let img = if picture || !listed {
            match look::picture(&mut c, screen, &view, false, self.opts.long_edge).await? {
                Some((img, _)) => Some(img),
                None => return Err(Error::Other(TAKEN.into())),
            }
        } else {
            None
        };
        let mut text = String::new();
        if let Some(why) = view.closed {
            text.push_str(why);
            text.push('\n');
        } else if listed {
            text.push_str(&view.snap.compact());
        } else {
            text.push_str(&view.snap.headline());
        }
        text.push_str("\nOpen windows, front first:\n");
        text.push_str(&windows_text(&view.windows));
        if let Some(i) = &img {
            text.push_str(&format!(
                "\nThe screenshot is {}x{} pixels; @x,y in an action means a pixel of it.\n",
                i.width, i.height
            ));
        }
        let picture = img.as_ref().map(|i| Picture {
            jpeg: i.jpeg.clone(),
            width: i.width,
            height: i.height,
        });
        self.seen = Some(Seen {
            img,
            overview: false,
            snap: view.snap,
            stale: false,
            at: Instant::now(),
            tabbed_from: None,
        });
        Ok(Sight { text, picture })
    }

    /// Runs action lines, stopping at the first one that cannot run, and waits for the screen
    /// to settle.
    pub async fn act<S, T, I, O>(
        &mut self,
        screen: &mut S,
        tree: &mut T,
        input: &mut I,
        op: &mut O,
        lines: &str,
    ) -> Result<Acted>
    where
        S: ScreenSource,
        T: UiTree,
        I: Injector,
        O: Operator,
    {
        let actions = parse_plan(lines).map_err(|e| Error::Parse(e.to_string()))?;
        if actions.is_empty() {
            return Err(Error::Parse("there is no action line in that".into()));
        }
        if actions.len() > MAX_LINES {
            return Err(Error::Parse(format!(
                "{} lines at once is too many: send at most {MAX_LINES}, then look",
                actions.len()
            )));
        }
        let kept = self.kept.take();
        let kept = kept.unwrap_or_else(|| Kept::new(self.opts.policy.clone()));
        let mut c = Cockpit::resume(tree, input, op, &self.opts, kept);
        if self.seen.is_none() {
            // Keys and `open` need no view, but the rules want to know what is in front.
            let view = look::look(&mut c);
            self.seen = Some(Seen::listed(view.snap));
            c.history.clear();
        }
        let Some(seen) = self.seen.as_mut() else {
            return Ok(Acted::default());
        };
        // The other program took its time: what it was shown has to be found again.
        seen.stale = seen.is_old();
        let mut ended = None;
        for a in &actions {
            let flow = match c.run(a, seen).await {
                Ok(f) => f,
                // The program must know what ran before it broke.
                Err(e) if c.executed > 0 => {
                    c.history.push(format!("{a}  # failed: {e}"));
                    break;
                }
                Err(e) => return Err(e),
            };
            match flow {
                Flow::Next => {}
                Flow::Look => break,
                Flow::End(Outcome::Done) => break,
                Flow::End(o) => {
                    ended = Some(o);
                    break;
                }
            }
            if let Action::Say(text) = a {
                c.history
                    .push(format!("say \"{text}\"  # shown to the person"));
            }
        }
        if ended.is_none() {
            let settled = crate::settle::settle(screen, self.opts.settle, || c.op.stop_requested());
            if settled.is_ok_and(|s| s.stopped) {
                c.input.release_all()?;
                ended = Some(Outcome::Stopped);
            }
        }
        if ended == Some(Outcome::Stopped) {
            c.op.event(FlightEvent::Say(TAKEN));
        }
        let notes = std::mem::take(&mut c.history);
        self.kept = Some(c.keep());
        Ok(Acted { notes, ended })
    }
}

/// What the planning program is told when the person takes over.
const TAKEN: &str = "The person took the controls.";
