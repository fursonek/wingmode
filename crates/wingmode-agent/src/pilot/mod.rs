//! The flight loop: look (accessibility tree, screenshot or both) → model → action lines →
//! safety gate → input, up to `max_steps` times.
//!
//! - `steps`: one step after another, from the view to the model's reply.
//! - `look`: the controls, the windows and the picture of one step, less what is private.
//! - `cockpit`: one action line through the gate, and what happens next.
//! - `moves`: what an action comes down to at the pointer, the keys and the controls.
//! - `windows`: which window a click really lands in, and which ones are private.
//! - `seen`: what the model was shown, and how its targets map to the desktop.
//! - `guard`: notices a flight that goes round in circles.
//! - `history`: the text the model gets about what was done so far.
//! - `hands`: the same eyes and hands for a program that does its own planning.

mod cockpit;
mod guard;
mod hands;
mod history;
mod look;
mod moves;
mod seen;
mod steps;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_hands;
#[cfg(test)]
mod tests_reflex;
#[cfg(test)]
mod tests_rules;
#[cfg(test)]
mod tests_tools;
#[cfg(test)]
mod tests_world;
mod windows;

use std::sync::Arc;
use std::time::{Duration, Instant};

pub use hands::{Acted, Hands, Picture, Sight};
use wingmode_config::Settings;
use wingmode_core::{
    Action, Injector, Price, Provider, Result, RiskClass, ScreenSource, Tools, UiSnapshot, UiTree,
    Usage,
};
use wingmode_models::prompt;
use wingmode_safety::{PhysicalApproval, Policy, ReviewRequest};

use crate::trace::Trace;

#[derive(Debug, Clone)]
pub struct FlightOptions {
    pub task: String,
    pub max_steps: u32,
    /// `false` (the default) prints the plan and touches nothing.
    pub live: bool,
    pub long_edge: u32,
    pub jpeg_quality: u8,
    pub glide_ms: u32,
    /// After a batch, wait for the screen to stop changing before the next screenshot.
    pub settle: crate::settle::SettlePolicy,
    pub max_tokens: u32,
    /// Tree, pixels or both.
    pub tier: TierPolicy,
    /// How long an accessibility snapshot may take before the step uses pixels.
    pub tree_budget: Duration,
    /// Try tier 0 (no model) for simple requests such as "scroll down" or "click Save".
    pub reflex: bool,
    /// Earlier tasks in this session and how they ended, oldest first, so a follow-up such as
    /// "now send that list to Fez" knows what "that list" is and does not redo it.
    pub earlier: Vec<String>,
    /// A folder for a detailed trace of this flight (prompts, replies, screenshots sent).
    pub trace: Option<std::path::PathBuf>,
    /// The person's own rules on top of the built-in ones.
    pub policy: Policy,
    /// Stop when the model has cost this much.
    pub budget: Option<Budget>,
    /// Tools of other programs the flight may call.
    pub tools: Option<Arc<dyn Tools>>,
    /// Prefer Bangla (+ mixed English) when interpreting transcribed tasks. Only set for the Bangla STT model.
    pub prefer_bangla: bool,
}

/// The most a flight may spend on the model.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Budget {
    pub usd: f64,
    pub price: Price,
}

/// What the model is shown each step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TierPolicy {
    /// The tree alone when it is rich (outside browsers), else the tree and a screenshot,
    /// else a screenshot.
    #[default]
    Auto,
    Pixels,
    /// The tree alone whenever there is one.
    Tree,
    Both,
}

/// Desktop shells powered by Chromium/Electron whose accessibility trees are frequently sparse
/// or truncated on toolbars/tabs, so `TierPolicy::Auto` should attach a screenshot.
const SHELL_APPS: &[&str] = &[
    "code.exe",
    "cursor.exe",
    "discord.exe",
    "slack.exe",
    "teams.exe",
    "ms-teams.exe",
    "olk.exe",
    "spotify.exe",
    "obsidian.exe",
    "telegram.exe",
    "notion.exe",
    "figma.exe",
];

fn needs_screenshot_app(app: &str) -> bool {
    let lower = app.to_ascii_lowercase();
    wingmode_safety::lists::BROWSERS.contains(&lower.as_str())
        || SHELL_APPS.contains(&lower.as_str())
}

impl TierPolicy {
    /// `WINGMODE_TIER=auto|pixels|tree|both`, default `auto`.
    pub fn from_env() -> Self {
        match std::env::var("WINGMODE_TIER").as_deref() {
            Ok("pixels") => Self::Pixels,
            Ok("tree") => Self::Tree,
            Ok("both") => Self::Both,
            _ => Self::Auto,
        }
    }

    /// `(send the screenshot, send the tree, tier name for the log)`.
    fn pick(self, snap: &UiSnapshot) -> (bool, bool, &'static str) {
        let has_tree = !snap.elements.is_empty();
        let web_shell = needs_screenshot_app(&snap.app);
        match self {
            _ if !has_tree => (true, false, "pixels"),
            Self::Pixels => (true, false, "pixels"),
            Self::Tree => (false, true, "tree"),
            Self::Both => (true, true, "tree+pixels"),
            Self::Auto if snap.is_rich() && !snap.truncated && !web_shell => (false, true, "tree"),
            Self::Auto => (true, true, "tree+pixels"),
        }
    }
}

impl FlightOptions {
    pub fn new(task: impl Into<String>) -> Self {
        Self {
            task: task.into(),
            max_steps: 40,
            live: false,
            // One size every step: coordinates in the history stay comparable, and small text
            // stays readable.
            long_edge: look::LOOK_LONG_EDGE,
            jpeg_quality: 70,
            glide_ms: 80,
            settle: crate::settle::SettlePolicy::default(),
            max_tokens: 4096,
            tier: TierPolicy::from_env(),
            tree_budget: Duration::from_millis(800),
            reflex: true,
            earlier: Vec::new(),
            trace: None,
            policy: Policy::default(),
            budget: None,
            tools: None,
            prefer_bangla: false,
        }
    }

    /// A flight the way the person set Wingmode up. `price` is what the chosen model charges;
    /// without it there is no way to keep to the spending limit.
    pub fn from_settings(task: impl Into<String>, s: &Settings, price: Option<Price>) -> Self {
        Self {
            live: s.live,
            max_steps: s.max_steps,
            tier: match s.sees.as_str() {
                "pixels" => TierPolicy::Pixels,
                "both" => TierPolicy::Both,
                "tree" => TierPolicy::Tree,
                _ => TierPolicy::from_env(),
            },
            reflex: s.reflex,
            prefer_bangla: s.prefer_bangla
                && matches!(
                    s.voice_model.trim().to_ascii_lowercase().as_str(),
                    "bangla" | "omni"
                ),
            policy: Policy {
                deny: s.deny.clone(),
                only: None,
                ask_always: s.ask_always,
            },
            budget: s
                .budget()
                .zip(price)
                .map(|(usd, price)| Budget { usd, price }),
            ..Self::new(task)
        }
    }
}

/// How a flight ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Done,
    DryRun,
    MaxSteps,
    /// The person took the controls (pressed Esc twice, or pressed Stop).
    Stopped,
    /// The person said no at a hold.
    Declined,
    /// The model kept repeating the same actions with no progress.
    Stuck,
    /// The flight reached its spending limit.
    OverBudget,
}

#[derive(Debug, Clone)]
pub struct FlightReport {
    pub outcome: Outcome,
    pub steps: u32,
    pub actions: u32,
    pub usage: Usage,
    /// What the model had to tell the person at the end: a word that it is done, or the text
    /// they asked for. Empty when it said nothing.
    pub answer: String,
}

/// What the pilot tells the operator.
#[derive(Debug, Clone)]
pub enum FlightEvent<'a> {
    Step {
        n: u32,
    },
    Planned {
        actions: &'a [Action],
        /// The same, for a person to read.
        deeds: &'a [String],
        usage: Usage,
        encode: Duration,
        model: Duration,
        /// From the request to the first complete action line, when the reply streamed.
        first_line: Option<Duration>,
        /// `tree`, `pixels` or `tree+pixels`.
        tier: &'static str,
    },
    /// What the model is shown this step (`reflex`, `tree`, `pixels`, `tree+pixels`), before
    /// it is asked.
    Tier(&'static str),
    Waypoint {
        n: u32,
        text: &'a str,
    },
    /// It runs now. `deed` says it for a person: `Clicks “Send”`.
    Act {
        action: &'a Action,
        deed: &'a str,
        /// It types a password or a code: show the deed, never the action itself.
        secret: bool,
    },
    /// Not run, and why.
    Skipped {
        action: &'a Action,
        why: &'a str,
    },
    Say(&'a str),
    /// The model did not answer; the flight asks again after a pause.
    Retry {
        attempt: u32,
        why: &'a str,
    },
    /// The safety gate's decision on an input action, before it runs.
    Gate {
        action: &'a Action,
        deed: &'a str,
        class: RiskClass,
        verdict: Verdict,
        why: &'a str,
        /// It types a password or a code, which must not be shown or written down.
        secret: bool,
    },
}

/// What the gate and the person decided about one action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Safe by the rules.
    Go,
    /// Held, and the person approved with a physical press.
    Approved,
    /// Held, and the person said no (or did not answer with their own hands).
    Declined,
    /// Wingmode will not do it.
    Refused,
}

impl Verdict {
    pub const fn as_str(self) -> &'static str {
        match self {
            Verdict::Go => "go",
            Verdict::Approved => "approved",
            Verdict::Declined => "declined",
            Verdict::Refused => "refused",
        }
    }
}

/// The person at the controls: answers holds, can stop the flight, sees events.
pub trait Operator {
    /// Shows the review card. Returns the person's approval, which only a physical click or
    /// key press can produce; `None` means no.
    fn confirm(&mut self, req: &ReviewRequest) -> Option<PhysicalApproval>;
    /// Polled before every action.
    fn stop_requested(&mut self) -> bool;
    fn event(&mut self, ev: FlightEvent<'_>);
}

/// How often a wait checks whether the person took the controls.
const STOP_POLL: Duration = Duration::from_millis(12);

/// Sleeps for `d`, or less if a stop is requested. Returns `true` when stopped.
async fn sleep_or_stop<O: Operator>(op: &mut O, d: Duration) -> bool {
    let end = Instant::now() + d;
    loop {
        if op.stop_requested() {
            return true;
        }
        let now = Instant::now();
        if now >= end {
            return false;
        }
        tokio::time::sleep((end - now).min(STOP_POLL)).await;
    }
}

/// Flies one task. In dry-run mode it plans one step, reports it and returns.
///
/// In a live flight the model's reply streams in, and each action line runs as soon as it is
/// complete, while the model is still writing the next one.
pub async fn fly<S, T, I, P, O>(
    screen: &mut S,
    tree: &mut T,
    input: &mut I,
    provider: &P,
    op: &mut O,
    opts: &FlightOptions,
) -> Result<FlightReport>
where
    S: ScreenSource,
    T: UiTree,
    I: Injector,
    P: Provider + Sync,
    O: Operator,
{
    let tools = opts.tools.as_ref().map(|t| t.list()).unwrap_or_default();
    let system = prompt::system(&tools);
    let trace = Trace::open(opts.trace.as_deref(), &opts.task, &system);
    let started = Instant::now();
    let r = steps::fly_steps(screen, tree, input, provider, op, opts, &system, &trace).await;
    if trace.is_on() {
        trace.end(&match &r {
            Ok(rep) => serde_json::json!({
                "outcome": format!("{:?}", rep.outcome),
                "steps": rep.steps,
                "actions": rep.actions,
                "usage": rep.usage,
                "secs": started.elapsed().as_secs_f32(),
            }),
            Err(e) => serde_json::json!({
                "error": e.to_string(),
                "secs": started.elapsed().as_secs_f32(),
            }),
        });
    }
    r
}
