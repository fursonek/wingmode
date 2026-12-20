//! The flight loop: look (accessibility tree, screenshot or both) → model → action lines →
//! safety gate → input, up to `max_steps` times.

use std::time::{Duration, Instant};

use wingmode_core::{
    Action, Error, Injector, Motion, PlanRequest, Point, Provider, Result, RiskClass, ScreenSource,
    ScrollDir, Target, UiElement, UiSnapshot, UiTree, Usage,
};
use wingmode_models::{parse_plan, prompt};
use wingmode_safety::{Context, Decision, Gate, Permit, PhysicalApproval, ReviewRequest};
use wingmode_vision::{EncodedImage, encode_for_model};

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

/// Most recent non-note history lines kept verbatim in the per-step prompt.
const MAX_HISTORY_ENTRIES: usize = 40;
/// Cap on synchronous per-action UIA re-resolution so stalled COM apps cannot freeze a batch.
const RERUN_TREE_BUDGET: Duration = Duration::from_millis(1200);
/// Brief pause after clicking an input field in real flights so slow apps accept focus before Ctrl+A.
const TYPE_FOCUS_SETTLE: Duration = Duration::from_millis(45);

fn needs_screenshot_app(app: &str) -> bool {
    let lower = app.to_ascii_lowercase();
    wingmode_safety::lists::BROWSERS.contains(&lower.as_str())
        || SHELL_APPS.contains(&lower.as_str())
}

/// Keeps every `note` line (remembered facts) plus the most recent `max_entries` action/feedback
/// lines so long flights stay within budget without forgetting earlier findings.
fn compact_history(history: &[String], max_entries: usize) -> Vec<String> {
    if history.len() <= max_entries {
        return history.to_vec();
    }
    let split = history.len().saturating_sub(max_entries);
    let mut out = Vec::new();
    let mut omitted = 0usize;
    for line in &history[..split] {
        if line.starts_with("note ") {
            out.push(line.clone());
        } else {
            omitted += 1;
        }
    }
    if omitted > 0 {
        out.push(format!("({omitted} earlier actions omitted)"));
    }
    out.extend_from_slice(&history[split..]);
    out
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
            max_steps: 15,
            live: false,
            long_edge: 1280,
            jpeg_quality: 70,
            glide_ms: 80,
            settle: crate::settle::SettlePolicy::default(),
            max_tokens: 4096,
            tier: TierPolicy::from_env(),
            tree_budget: Duration::from_millis(800),
            reflex: true,
            earlier: Vec::new(),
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
}

#[derive(Debug, Clone)]
pub struct FlightReport {
    pub outcome: Outcome,
    pub steps: u32,
    pub actions: u32,
    pub usage: Usage,
}

/// What the pilot tells the operator.
#[derive(Debug, Clone)]
pub enum FlightEvent<'a> {
    Step {
        n: u32,
    },
    Planned {
        actions: &'a [Action],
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
    Act(&'a Action),
    /// Not run, and why.
    Skipped {
        action: &'a Action,
        why: &'a str,
    },
    Say(&'a str),
    /// The safety gate's decision on an input action, before it runs.
    Gate {
        action: &'a Action,
        class: RiskClass,
        verdict: Verdict,
        why: &'a str,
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

/// The element id an action targets, if any.
fn target_of(a: &Action) -> Option<u32> {
    match a {
        Action::Click {
            target: Target::Element(id),
            ..
        } => Some(*id),
        Action::Type {
            target: Some(Target::Element(id)),
            ..
        }
        | Action::Scroll {
            target: Some(Target::Element(id)),
            ..
        } => Some(*id),
        _ => None,
    }
}

/// What the model was shown this step, for resolving its targets.
struct Seen {
    img: Option<EncodedImage>,
    snap: UiSnapshot,
    /// An input action ran since `snap` was taken, so element bounds may have moved.
    stale: bool,
}

impl Seen {
    fn element<T: UiTree>(&self, tree: &mut T, id: u32, budget: Duration) -> Result<UiElement> {
        let old = self
            .snap
            .get(id)
            .cloned()
            .ok_or_else(|| Error::Other(format!("e{id} is not in this step's tree")))?;
        if !self.stale {
            return Ok(old);
        }
        // The screen changed since the snapshot: find the same element again with a bounded timeout
        // so a slow Chromium/Electron COM call cannot stall the step for 10 seconds.
        let fresh = tree.snapshot(budget.min(RERUN_TREE_BUDGET))?;
        fresh.find_again(&old).cloned().ok_or_else(|| {
            Error::Stale(format!(
                "e{id} {} \"{}\" is gone after the last action",
                old.role, old.name
            ))
        })
    }

    fn point<T: UiTree>(&self, tree: &mut T, t: Target, budget: Duration) -> Result<Point> {
        match t {
            Target::Pixel(p) => self
                .img
                .as_ref()
                .map(|i| i.to_desktop(p))
                .ok_or_else(|| Error::Other("no screenshot this step: use element ids".into())),
            Target::Element(id) => Ok(self.element(tree, id, budget)?.center()),
        }
    }

    /// The desktop points of `a`'s targets, in order.
    fn points<T: UiTree>(&self, tree: &mut T, a: &Action, budget: Duration) -> Result<Vec<Point>> {
        let targets: Vec<Target> = match a {
            Action::Click { target, .. } => vec![*target],
            Action::Type { target, .. } | Action::Scroll { target, .. } => {
                target.iter().copied().collect()
            }
            Action::Drag { from, to } => vec![*from, *to],
            _ => vec![],
        };
        targets
            .into_iter()
            .map(|t| self.point(tree, t, budget))
            .collect()
    }

    /// The element `a` targets, for the safety rules and the history.
    fn target_element(&self, a: &Action) -> Option<&UiElement> {
        let t = match a {
            Action::Click { target, .. } => Some(*target),
            Action::Type { target, .. } | Action::Scroll { target, .. } => *target,
            _ => None,
        };
        match t {
            Some(Target::Element(id)) => self.snap.get(id),
            _ => None,
        }
    }
}

/// Runs one action. The permit must have been issued for exactly this action.
/// `pts` are the action's targets as desktop points, from [`Seen::points`].
fn execute<I: Injector>(
    input: &mut I,
    permit: &Permit,
    a: &Action,
    role: Option<&str>,
    pts: &[Point],
    glide: Motion,
) -> Result<Option<String>> {
    if !permit.covers(a) {
        return Err(Error::Input(format!("no permit for `{a}`")));
    }
    let at = |i: usize| {
        pts.get(i)
            .copied()
            .ok_or_else(|| Error::Other(format!("`{a}` has no resolved target")))
    };
    match a {
        Action::Click { button, count, .. } => {
            input.pointer_move(at(0)?, glide)?;
            input.click(*button, *count)?;
        }
        Action::Type { target, text } => {
            if target.is_some() {
                input.pointer_move(at(0)?, glide)?;
                input.click(wingmode_core::MouseButton::Left, 1)?;
                if !matches!(glide, Motion::Instant) {
                    std::thread::sleep(TYPE_FOCUS_SETTLE);
                }
                // Typing into a field means filling it, not appending to whatever a search
                // box still holds; into a document, it means writing at its end, not where
                // the click happened to land.
                use wingmode_core::{Chord, Key, Modifier};
                match role {
                    Some("edit" | "combobox") => {
                        input.key(&Chord::new(vec![Modifier::Ctrl], Key::Char('a')))?;
                        if text.is_empty() {
                            input.key(&Chord::new(vec![], Key::Backspace))?;
                            return Ok(None);
                        }
                    }
                    Some("document") => {
                        input.key(&Chord::new(vec![Modifier::Ctrl], Key::End))?;
                    }
                    _ => {}
                }
            }
            if !text.is_empty() {
                input.type_text(text)?;
            }
        }
        Action::Key(chord) => input.key(chord)?,
        Action::Scroll {
            target,
            dir,
            amount,
        } => {
            if target.is_some() {
                input.pointer_move(at(0)?, glide)?;
            }
            let n = *amount as i32;
            let (dx, dy) = match dir {
                ScrollDir::Up => (0, n),
                ScrollDir::Down => (0, -n),
                ScrollDir::Left => (-n, 0),
                ScrollDir::Right => (n, 0),
            };
            input.scroll(dx, dy)?;
        }
        Action::Drag { .. } => {
            input.pointer_move(at(0)?, glide)?;
            input.button(wingmode_core::MouseButton::Left, true)?;
            let r = input.pointer_move(at(1)?, Motion::Glide { ms: 200 });
            input.button(wingmode_core::MouseButton::Left, false)?;
            r?;
        }
        Action::Focus(name) => {
            return Ok(Some(match input.focus_window(name)? {
                Some(title) => format!("{a}  # focused \"{title}\""),
                None => format!("{a}  # no window title matched"),
            }));
        }
        _ => {}
    }
    Ok(None)
}

/// Earlier tasks and the sub-task list, as shown to the model.
fn board(earlier: &[String], tasks: &[(String, bool)]) -> String {
    let mut s = String::new();
    if !earlier.is_empty() {
        s.push_str(
            "\nEarlier tasks in this session, oldest first, already finished (for context: \"it\", \"that\"; do not redo them):\n",
        );
        for e in earlier {
            s.push_str("- ");
            s.push_str(e);
            s.push('\n');
        }
    }
    if !tasks.is_empty() {
        s.push_str("\nYour sub-tasks:\n");
        for (i, (t, done)) in tasks.iter().enumerate() {
            let mark = if *done { "done" } else { "open" };
            s.push_str(&format!("#{} [{mark}] {t}\n", i + 1));
        }
    }
    s
}

/// What to do after one action.
enum Flow {
    /// On to the next action.
    Next,
    /// The view changed under the plan: stop this batch and look again.
    Look,
    /// The flight is over.
    End(Outcome),
}

/// Everything an action needs while it runs, kept across steps.
struct Cockpit<'a, T, I, O> {
    tree: &'a mut T,
    input: &'a mut I,
    op: &'a mut O,
    opts: &'a FlightOptions,
    gate: Gate,
    history: Vec<String>,
    executed: u32,
    waypoints: u32,
    glide: Motion,
    /// The model asked to see the screen next step (`look`).
    want_pixels: bool,
    /// Something besides wp and say happened this step.
    acted: bool,
    /// The model's sub-task list (`task`): text and whether it is done.
    tasks: Vec<(String, bool)>,
    /// Input actions run this step and the step before, to notice a model going round in
    /// circles.
    step_lines: Vec<String>,
    prev_lines: Vec<String>,
    prev_prev_lines: Vec<String>,
    repeats: u32,
    oscillations: u32,
    scroll_unchanged: u32,
    unchanged_streak: u32,
    prev_fg: Option<(String, String)>,
}

impl<T: UiTree, I: Injector, O: Operator> Cockpit<'_, T, I, O> {
    fn stopped(&mut self) -> Result<Flow> {
        self.input.release_all()?;
        Ok(Flow::End(Outcome::Stopped))
    }

    /// Runs one action line through the gate and the injector.
    async fn run(&mut self, a: &Action, seen: &mut Seen) -> Result<Flow> {
        if self.op.stop_requested() {
            return self.stopped();
        }
        match a {
            Action::Done => return Ok(Flow::End(Outcome::Done)),
            Action::Say(text) => self.op.event(FlightEvent::Say(text)),
            Action::Task(op) => {
                self.acted = true;
                match op {
                    wingmode_core::TaskOp::Add(text) => self.tasks.push((text.clone(), false)),
                    wingmode_core::TaskOp::Done(n) => {
                        if let Some(t) = self.tasks.get_mut(*n as usize - 1) {
                            t.1 = true;
                        }
                    }
                }
            }
            Action::Note(text) => {
                self.acted = true;
                self.op.event(FlightEvent::Say(&format!("Noted: {text}")));
                self.history.push(a.to_string());
            }
            Action::Look => {
                self.acted = true;
                self.want_pixels = true;
                self.history.push(a.to_string());
                return Ok(Flow::Look);
            }
            Action::Waypoint(text) => {
                self.waypoints += 1;
                self.op.event(FlightEvent::Waypoint {
                    n: self.waypoints,
                    text,
                });
                self.history.push(a.to_string());
            }
            Action::Wait { ms } => {
                if sleep_or_stop(self.op, Duration::from_millis(*ms as u64)).await {
                    return self.stopped();
                }
                self.history.push(a.to_string());
            }
            Action::Hold { class, question } => {
                // The hold covers the next input action; the gate asks when it comes.
                self.gate.declare(*class, question.clone());
                self.history.push(a.to_string());
            }
            _ => {
                self.acted = true;
                return self.input_action(a, seen);
            }
        }
        if matches!(a, Action::Wait { .. } | Action::Hold { .. }) {
            self.acted = true;
        }
        Ok(Flow::Next)
    }

    fn input_action(&mut self, a: &Action, seen: &mut Seen) -> Result<Flow> {
        let mut ctx = self
            .input
            .foreground()
            .map(|f| Context::new(f.app, f.title))
            .unwrap_or_default();
        // Resolve element targets BEFORE classifying so a stale snapshot in a multi-line
        // streamed batch cannot mask a newly changed button name or password field.
        let (element, mut resolved_pts) = match target_of(a) {
            Some(id) => match seen.element(self.tree, id, self.opts.tree_budget) {
                Ok(el) => {
                    let center = el.center();
                    (Some(el), Some(vec![center]))
                }
                Err(Error::Stale(why)) => {
                    self.op.event(FlightEvent::Skipped {
                        action: a,
                        why: &why,
                    });
                    self.history.push(format!("{a}  # not done: {why}"));
                    return Ok(Flow::Look);
                }
                Err(e) => {
                    let why = e.to_string();
                    self.op.event(FlightEvent::Skipped {
                        action: a,
                        why: &why,
                    });
                    self.history.push(format!("{a}  # skipped: {why}"));
                    return Ok(Flow::Next);
                }
            },
            None => (seen.target_element(a).cloned(), None),
        };
        ctx.element = element.as_ref().map(|e| wingmode_safety::Element {
            role: e.role.clone(),
            name: e.name.clone(),
            is_password: e.is_password,
        });
        let mut held = false;
        let permit = match self.gate.authorize(a, &ctx) {
            Decision::Go(p) => {
                self.op.event(FlightEvent::Gate {
                    action: a,
                    class: p.class(),
                    verdict: Verdict::Go,
                    why: "",
                });
                p
            }
            Decision::Hold(mut req) => {
                held = true;
                req.mark_shown();
                let answer = self.op.confirm(&req);
                let verdict = if answer.is_some() {
                    Verdict::Approved
                } else {
                    Verdict::Declined
                };
                self.op.event(FlightEvent::Gate {
                    action: a,
                    class: req.class,
                    verdict,
                    why: &req.why,
                });
                match answer {
                    Some(yes) => {
                        self.history.push(format!("{a}  # the person approved"));
                        self.gate.approve(req, yes)
                    }
                    None => {
                        self.input.release_all()?;
                        return Ok(Flow::End(Outcome::Declined));
                    }
                }
            }
            Decision::Refuse(why) => {
                self.op.event(FlightEvent::Gate {
                    action: a,
                    class: RiskClass::Secret,
                    verdict: Verdict::Refused,
                    why: &why,
                });
                self.op.event(FlightEvent::Skipped {
                    action: a,
                    why: &why,
                });
                self.history.push(format!("{a}  # refused: {why}"));
                self.history
                    .push("(the rest of that reply did not run: plan from this view)".into());
                return Ok(Flow::Look);
            }
        };
        // TOCTOU check: if the person spent time answering a hold, confirm the target element
        // is still present and unchanged before acting.
        if held
            && let (Some(id), Some(prev)) = (target_of(a), element.as_ref())
            && let Ok(fresh) = self.tree.snapshot(self.opts.tree_budget)
        {
            match fresh.find_again(prev) {
                Some(now_el)
                    if now_el.name == prev.name
                        && now_el.role == prev.role
                        && now_el.is_password == prev.is_password =>
                {
                    resolved_pts = Some(vec![now_el.center()]);
                }
                _ => {
                    let why = format!(
                        "e{id} {} \"{}\" changed while waiting for approval",
                        prev.role, prev.name
                    );
                    self.op.event(FlightEvent::Skipped {
                        action: a,
                        why: &why,
                    });
                    self.history.push(format!("{a}  # not done: {why}"));
                    return Ok(Flow::Look);
                }
            }
        }
        let pts = match resolved_pts {
            Some(p) => p,
            None => match seen.points(self.tree, a, self.opts.tree_budget) {
                Ok(p) => p,
                Err(Error::Stale(why)) => {
                    // The view changed under the plan: look again before going on.
                    self.op.event(FlightEvent::Skipped {
                        action: a,
                        why: &why,
                    });
                    self.history.push(format!("{a}  # not done: {why}"));
                    return Ok(Flow::Look);
                }
                Err(e) => {
                    let why = e.to_string();
                    self.op.event(FlightEvent::Skipped {
                        action: a,
                        why: &why,
                    });
                    self.history.push(format!("{a}  # skipped: {why}"));
                    return Ok(Flow::Next);
                }
            },
        };
        self.op.event(FlightEvent::Act(a));
        // Prefer direct accessibility patterns (Invoke / Toggle / ValuePattern) when targeting
        // an element after safety authorization and TOCTOU verification; fall back cleanly to
        // synthetic mouse/keyboard injection whenever unsupported.
        if let Some(el) = element.as_ref()
            && target_of(a).is_some()
        {
            let handled = match a {
                Action::Click {
                    button: wingmode_core::MouseButton::Left,
                    count: 1,
                    ..
                } => self.tree.try_invoke(el).unwrap_or(false),
                Action::Type { text, .. } if !text.contains('\n') && !text.contains('\r') => {
                    self.tree.try_set_value(el, text).unwrap_or(false)
                }
                _ => false,
            };
            if handled {
                seen.stale = true;
                self.executed += 1;
                if !permit.approved() {
                    self.history
                        .push(format!("{a}  # {} \"{}\" (native)", el.role, el.name));
                }
                self.step_lines.push(a.to_string());
                return Ok(Flow::Next);
            }
            // If ValuePattern wasn't available, ask UIA for direct keyboard focus before falling
            // back to synthetic click + Ctrl+A so slow apps don't select the whole page.
            if matches!(a, Action::Type { .. }) {
                let _ = self.tree.try_focus(el);
            }
        }
        let role = element.as_ref().map(|e| e.role.as_str());
        let result = execute(self.input, &permit, a, role, &pts, self.glide);
        seen.stale = true;
        match result {
            Ok(note) => {
                self.executed += 1;
                if !permit.approved() {
                    let line = match (&note, &element) {
                        (Some(n), _) => n.clone(),
                        (None, Some(e)) => format!("{a}  # {} \"{}\"", e.role, e.name),
                        (None, None) => a.to_string(),
                    };
                    self.history.push(line);
                }
                self.step_lines.push(a.to_string());
                Ok(Flow::Next)
            }
            Err(e @ Error::Other(_)) => {
                let why = e.to_string();
                self.op.event(FlightEvent::Skipped {
                    action: a,
                    why: &why,
                });
                self.history.push(format!("{a}  # skipped: {why}"));
                // The lines after it assumed it worked.
                self.history
                    .push("(the rest of that reply did not run: plan from this view)".into());
                Ok(Flow::Look)
            }
            Err(e) => {
                let why = e.to_string();
                self.op.event(FlightEvent::Skipped {
                    action: a,
                    why: &why,
                });
                let _ = self.input.release_all();
                // The injector stops early when the person takes the controls.
                if self.op.stop_requested() {
                    return Ok(Flow::End(Outcome::Stopped));
                }
                Err(e)
            }
        }
    }

    /// Runs a batch that is already known in full (the reflex tier).
    async fn run_all(&mut self, actions: &[Action], seen: &mut Seen) -> Result<Flow> {
        for a in actions {
            match self.run(a, seen).await? {
                Flow::Next => {}
                f => return Ok(f),
            }
        }
        Ok(Flow::Next)
    }

    /// Awaits `fut`, or `None` if the person takes the controls first.
    async fn unless_stopped<F: Future>(&mut self, fut: F) -> Option<F::Output> {
        let mut fut = std::pin::pin!(fut);
        loop {
            tokio::select! {
                r = &mut fut => return Some(r),
                () = tokio::time::sleep(STOP_POLL) => {
                    if self.op.stop_requested() {
                        return None;
                    }
                }
            }
        }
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
    let mut c = Cockpit {
        tree,
        input,
        op,
        opts,
        gate: Gate::new(),
        history: Vec::new(),
        executed: 0,
        waypoints: 0,
        want_pixels: false,
        acted: true,
        tasks: Vec::new(),
        step_lines: Vec::new(),
        prev_lines: Vec::new(),
        prev_prev_lines: Vec::new(),
        repeats: 0,
        oscillations: 0,
        scroll_unchanged: 0,
        unchanged_streak: 0,
        prev_fg: None,
        glide: if opts.glide_ms == 0 {
            Motion::Instant
        } else {
            Motion::Glide { ms: opts.glide_ms }
        },
    };
    let mut usage = Usage::default();
    let report = |outcome, steps, actions, usage| {
        Ok(FlightReport {
            outcome,
            steps,
            actions,
            usage,
        })
    };

    for step in 1..=opts.max_steps {
        if c.op.stop_requested() {
            c.input.release_all()?;
            return report(Outcome::Stopped, step - 1, c.executed, usage);
        }
        c.op.event(FlightEvent::Step { n: step });
        // The same actions as the step before, or alternating A->B->A->B: the model is stuck
        // without noticing. Warn once with actionable feedback, then end the flight.
        let lines = std::mem::take(&mut c.step_lines);
        let only_scrolls = !lines.is_empty() && lines.iter().all(|l| l.starts_with("scroll"));
        if !lines.is_empty() && !only_scrolls && lines == c.prev_lines {
            c.repeats += 1;
            if c.repeats >= 2 {
                c.op.event(FlightEvent::Say(
                    "Stopped: the same actions three times in a row did not get anywhere.",
                ));
                c.input.release_all()?;
                return report(Outcome::Stuck, step - 1, c.executed, usage);
            }
            c.history.push(
                "(you did exactly the same actions as the step before: they did not do what you expected. Do something different, or say what is blocking you. The same actions again will end the flight)".into(),
            );
        } else if !lines.is_empty()
            && !only_scrolls
            && !c.prev_prev_lines.is_empty()
            && lines == c.prev_prev_lines
            && lines != c.prev_lines
        {
            c.oscillations += 1;
            c.repeats = 0;
            if c.oscillations >= 2 {
                c.op.event(FlightEvent::Say(
                    "Stopped: actions kept looping between the same two steps.",
                ));
                c.input.release_all()?;
                return report(Outcome::Stuck, step - 1, c.executed, usage);
            }
            c.history.push(
                "(you are alternating between the same two sets of actions without finishing. Break the cycle: use look, a different control, or say what is blocking you)".into(),
            );
        } else if !lines.is_empty() {
            c.repeats = 0;
            if !only_scrolls {
                c.oscillations = 0;
            }
        }
        if !lines.is_empty() {
            c.prev_prev_lines = std::mem::take(&mut c.prev_lines);
            c.prev_lines = lines;
        }
        // A step of only wp lines is a model treading water: say so, so it acts.
        if !std::mem::replace(&mut c.acted, false) {
            c.history
                .push("(the last reply did nothing: act, look, note what you see, or done)".into());
        }

        let snap = match opts.tier {
            TierPolicy::Pixels => UiSnapshot::default(),
            _ => c.tree.snapshot(opts.tree_budget).unwrap_or_else(|e| {
                tracing::warn!("accessibility snapshot failed, using pixels: {e}");
                UiSnapshot::default()
            }),
        };
        // Tier 0: a request simple enough for no model at all, if every action is safe.
        let reflexed = (step == 1 && opts.reflex)
            .then(|| crate::reflex::reflex(&opts.task, &snap))
            .flatten()
            .filter(|acts| {
                let fg = c.input.foreground();
                acts.iter().all(|a| {
                    let mut ctx = fg
                        .clone()
                        .map(|f| Context::new(f.app, f.title))
                        .unwrap_or_default();
                    ctx.element = target_of(a).and_then(|id| snap.get(id)).map(|e| {
                        wingmode_safety::Element {
                            role: e.role.clone(),
                            name: e.name.clone(),
                            is_password: e.is_password,
                        }
                    });
                    let r = wingmode_safety::classify(a, &ctx);
                    r.class == RiskClass::Safe && !r.refuse
                })
            });

        let flow = if let Some(mut acts) = reflexed {
            acts.push(Action::Done);
            c.op.event(FlightEvent::Tier("reflex"));
            c.op.event(FlightEvent::Planned {
                actions: &acts,
                usage: Usage::default(),
                encode: Duration::ZERO,
                model: Duration::ZERO,
                first_line: None,
                tier: "reflex",
            });
            if !opts.live {
                return report(Outcome::DryRun, step, 0, usage);
            }
            let mut seen = Seen {
                img: None,
                snap,
                stale: false,
            };
            c.run_all(&acts, &mut seen).await?
        } else {
            let (send_image, send_tree, tier) = if std::mem::take(&mut c.want_pixels) {
                (true, !snap.elements.is_empty(), "tree+pixels")
            } else {
                opts.tier.pick(&snap)
            };
            c.op.event(FlightEvent::Tier(tier));
            let t_cap = Instant::now();
            let img = if send_image {
                let frame = screen.latest()?;
                // Mask password/secret fields on the captured pixels before JPEG encoding.
                let pw_rects: Vec<wingmode_core::Rect> = snap
                    .elements
                    .iter()
                    .filter(|e| e.is_password)
                    .map(|e| e.bounds)
                    .collect();
                let safe_frame = wingmode_vision::mask_rects(&frame, &pw_rects);
                Some(encode_for_model(
                    safe_frame.as_ref(),
                    opts.long_edge,
                    opts.jpeg_quality,
                )?)
            } else {
                None
            };
            let encode = t_cap.elapsed();
            let tree_text = send_tree.then(|| snap.compact());

            let prompt_history = compact_history(&c.history, MAX_HISTORY_ENTRIES);
            let req = PlanRequest {
                system: prompt::SYSTEM.to_string(),
                user: prompt::user_message(
                    &opts.task,
                    step,
                    opts.max_steps,
                    prompt::View {
                        image: img.as_ref().map(|i| (i.width, i.height)),
                        tree: tree_text.as_deref(),
                        board: &board(&opts.earlier, &c.tasks),
                    },
                    &prompt_history,
                ),
                image_jpeg: img.as_ref().map(|i| i.jpeg.clone()),
                max_tokens: opts.max_tokens,
            };
            let mut seen = Seen {
                img,
                snap,
                stale: false,
            };
            let t = Instant::now();

            if !opts.live {
                // A preview: the whole plan, shown, nothing run.
                let Some(reply) = c.unless_stopped(provider.plan(&req)).await else {
                    c.input.release_all()?;
                    return report(Outcome::Stopped, step - 1, c.executed, usage);
                };
                let reply = reply?;
                usage.add(reply.usage);
                let actions = parse_plan(&reply.text).map_err(|e| Error::Parse(e.to_string()))?;
                if actions.is_empty() {
                    return Err(Error::Parse(
                        "the model replied with no action lines".into(),
                    ));
                }
                c.op.event(FlightEvent::Planned {
                    actions: &actions,
                    usage: reply.usage,
                    encode,
                    model: t.elapsed(),
                    first_line: None,
                    tier,
                });
                return report(Outcome::DryRun, step, 0, usage);
            }

            // Live: run each line as it streams in. The person can take the controls at any
            // moment; leaving this block drops the stream, which cancels the request.
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
            let on_line = move |l: &str| {
                let _ = tx.send(l.to_string());
            };
            let mut plan = std::pin::pin!(provider.plan_streaming(&req, &on_line));
            let mut pending = std::collections::VecDeque::new();
            let mut all: Vec<Action> = Vec::new();
            let mut reply = None;
            let mut first_line = None;
            let mut ignored_bad_line = false;
            let mut last_parse_err = None;
            let flow = 'stream: loop {
                while let Some(line) = pending.pop_front().or_else(|| rx.try_recv().ok()) {
                    let acts = match parse_plan(&line) {
                        Ok(a) => a,
                        Err(e) => {
                            // Ignore stray commentary/markdown lines when the model still emits
                            // valid action lines in the same reply; only fail if nothing parsed.
                            tracing::warn!(line = %line, error = %e, "ignoring non-action line");
                            if !ignored_bad_line {
                                ignored_bad_line = true;
                                c.history.push(
                                    "(ignored non-action line: reply with bare action lines only)"
                                        .into(),
                                );
                            }
                            last_parse_err = Some(e.to_string());
                            continue;
                        }
                    };
                    for a in acts {
                        first_line.get_or_insert_with(|| t.elapsed());
                        all.push(a.clone());
                        match c.run(&a, &mut seen).await? {
                            Flow::Next => {}
                            f => break 'stream f,
                        }
                    }
                }
                if reply.is_some() {
                    break Flow::Next;
                }
                tokio::select! {
                    r = &mut plan => reply = Some(r?),
                    Some(line) = rx.recv() => pending.push_back(line),
                    () = tokio::time::sleep(STOP_POLL) => {
                        if c.op.stop_requested() {
                            break c.stopped()?;
                        }
                    }
                }
            };
            let model = t.elapsed();
            let reply_usage = reply.as_ref().map(|r: &wingmode_core::PlanReply| r.usage);
            usage.add(reply_usage.unwrap_or_default());
            if all.is_empty() && matches!(flow, Flow::Next) {
                return Err(Error::Parse(last_parse_err.unwrap_or_else(|| {
                    "the model replied with no action lines".into()
                })));
            }
            tracing::info!(
                step,
                tier,
                uia_ms = seen.snap.took_ms,
                encode_ms = encode.as_millis() as u64,
                first_line_ms = first_line.map(|d| d.as_millis() as u64),
                model_ms = model.as_millis() as u64,
                "step timing"
            );
            c.op.event(FlightEvent::Planned {
                actions: &all,
                usage: reply_usage.unwrap_or_default(),
                encode,
                model,
                first_line,
                tier,
            });
            flow
        };
        if let Flow::End(outcome) = flow {
            return report(outcome, step, c.executed, usage);
        }

        let settled = crate::settle::settle(screen, opts.settle, || c.op.stop_requested())?;
        tracing::debug!(
            ms = settled.waited.as_millis() as u64,
            changes = settled.changes,
            ceiling = settled.hit_ceiling,
            "screen settled"
        );
        if settled.stopped {
            c.input.release_all()?;
            return report(Outcome::Stopped, step, c.executed, usage);
        }
        // Surface silent no-op actions to the model so it adapts instead of hallucinating forward.
        let fg_now = c.input.foreground().map(|f| (f.app, f.title));
        let fg_changed = fg_now != c.prev_fg;
        c.prev_fg = fg_now;
        if !c.step_lines.is_empty() {
            let only_scrolls = c.step_lines.iter().all(|l| l.starts_with("scroll"));
            if settled.changes == 0 && !fg_changed {
                if only_scrolls {
                    c.scroll_unchanged += 1;
                    if c.scroll_unchanged >= 3 {
                        c.op.event(FlightEvent::Say(
                            "Stopped: scrolling did not move the screen three times in a row.",
                        ));
                        c.input.release_all()?;
                        return report(Outcome::Stuck, step, c.executed, usage);
                    }
                    if c.scroll_unchanged == 2 {
                        c.history.push(
                            "(scrolling did not change the screen — you may be at the end of the page; stop scrolling and use note, look, or done)".into(),
                        );
                    }
                } else {
                    c.unchanged_streak += 1;
                    c.scroll_unchanged = 0;
                    if c.unchanged_streak == 1 {
                        c.history.push(
                            "(no visual change detected after your last actions — if you expected a UI change, try look, a keyboard shortcut, or a different control)".into(),
                        );
                    }
                }
            } else {
                c.unchanged_streak = 0;
                c.scroll_unchanged = 0;
            }
        }
    }
    report(Outcome::MaxSteps, opts.max_steps, c.executed, usage)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use wingmode_core::{
        Chord, Frame, MonitorId, MonitorInfo, MouseButton, NoTree, PlanReply, Rect,
    };

    struct FakeScreen(MonitorInfo, u32, u32);

    impl FakeScreen {
        fn new(w: u32, h: u32, origin: (i32, i32)) -> Self {
            Self(
                MonitorInfo {
                    id: MonitorId(0),
                    name: "fake".into(),
                    bounds: Rect::new(origin.0, origin.1, w as i32, h as i32),
                    scale: 1.0,
                    primary: true,
                },
                w,
                h,
            )
        }
    }

    impl ScreenSource for FakeScreen {
        fn monitor(&self) -> &MonitorInfo {
            &self.0
        }
        fn next_frame(&mut self, _: Duration) -> Result<Option<Frame>> {
            Ok(None)
        }
        fn latest(&mut self) -> Result<Frame> {
            Ok(Frame {
                monitor: self.0.clone(),
                seq: 1,
                captured_at: Instant::now(),
                width: self.1,
                height: self.2,
                data: Arc::from(vec![40u8; (self.1 * self.2 * 4) as usize]),
                dirty: vec![],
            })
        }
    }

    #[derive(Default)]
    struct Recorder(Vec<String>);

    impl Injector for Recorder {
        fn pointer_move(&mut self, to: Point, _: Motion) -> Result<()> {
            self.0.push(format!("move {},{}", to.x, to.y));
            Ok(())
        }
        fn button(&mut self, b: MouseButton, down: bool) -> Result<()> {
            self.0
                .push(format!("{b:?} {}", if down { "down" } else { "up" }));
            Ok(())
        }
        fn click(&mut self, b: MouseButton, n: u8) -> Result<()> {
            self.0.push(format!("click {b:?} x{n}"));
            Ok(())
        }
        fn scroll(&mut self, dx: i32, dy: i32) -> Result<()> {
            self.0.push(format!("scroll {dx} {dy}"));
            Ok(())
        }
        fn key(&mut self, c: &Chord) -> Result<()> {
            self.0.push(format!("key {c}"));
            Ok(())
        }
        fn type_text(&mut self, t: &str) -> Result<()> {
            self.0.push(format!("type {t}"));
            Ok(())
        }
        fn focus_window(&mut self, q: &str) -> Result<Option<String>> {
            self.0.push(format!("focus {q}"));
            Ok(Some(format!("{q} - App")))
        }
        fn release_all(&mut self) -> Result<()> {
            self.0.push("release_all".into());
            Ok(())
        }
    }

    struct Scripted(Mutex<Vec<&'static str>>);

    impl Scripted {
        fn new(replies: &[&'static str]) -> Self {
            Self(Mutex::new(replies.iter().rev().copied().collect()))
        }
    }

    impl Provider for Scripted {
        async fn plan(&self, req: &PlanRequest) -> Result<PlanReply> {
            assert!(
                req.image_jpeg
                    .as_ref()
                    .is_some_and(|j| j.starts_with(&[0xff, 0xd8]))
            );
            let text = self
                .0
                .lock()
                .unwrap()
                .pop()
                .expect("no more scripted replies");
            Ok(PlanReply {
                text: text.into(),
                usage: Usage {
                    input_tokens: 10,
                    output_tokens: 5,
                    cached_input_tokens: 0,
                },
            })
        }
    }

    struct Op {
        answer: bool,
        asked: Vec<String>,
        waypoints: Vec<String>,
    }

    impl Op {
        fn new(answer: bool) -> Self {
            Self {
                answer,
                asked: vec![],
                waypoints: vec![],
            }
        }
    }

    impl Operator for Op {
        fn confirm(&mut self, req: &ReviewRequest) -> Option<PhysicalApproval> {
            self.asked
                .push(format!("{} {}", req.class.as_str(), req.question));
            if !self.answer {
                return None;
            }
            PhysicalApproval::from_press(wingmode_input::PhysicalPress::simulated(), req)
        }
        fn stop_requested(&mut self) -> bool {
            false
        }
        fn event(&mut self, ev: FlightEvent<'_>) {
            if let FlightEvent::Waypoint { n, text } = ev {
                self.waypoints.push(format!("WP {n:02} {text}"));
            }
        }
    }

    fn opts(live: bool) -> FlightOptions {
        FlightOptions {
            live,
            tier: TierPolicy::Pixels,
            settle: crate::settle::SettlePolicy::none(),
            glide_ms: 0,
            ..FlightOptions::new("Open Notepad and type hello")
        }
    }

    const STEP1: &str = "wp \"Opening Notepad\"\nkey win+r\ntype \"notepad\"\nkey enter";
    const STEP2: &str = "wp \"Typing hello\"\ntype \"hello\"\ndone";

    #[tokio::test]
    async fn live_flight_runs_actions_in_order() {
        let (mut screen, mut input, mut op) = (
            FakeScreen::new(1920, 1080, (0, 0)),
            Recorder::default(),
            Op::new(true),
        );
        let r = fly(
            &mut screen,
            &mut NoTree,
            &mut input,
            &Scripted::new(&[STEP1, STEP2]),
            &mut op,
            &opts(true),
        )
        .await
        .unwrap();
        assert_eq!(r.outcome, Outcome::Done);
        assert_eq!(r.steps, 2);
        assert_eq!(
            input.0,
            ["key win+r", "type notepad", "key enter", "type hello"]
        );
        assert_eq!(op.asked, ["send Send from this window?"]);
        assert_eq!(
            op.waypoints,
            ["WP 01 Opening Notepad", "WP 02 Typing hello"]
        );
        assert_eq!(
            r.usage,
            Usage {
                input_tokens: 20,
                output_tokens: 10,
                cached_input_tokens: 0,
            }
        );
    }

    #[tokio::test]
    async fn declining_stops_before_the_action() {
        let (mut screen, mut input, mut op) = (
            FakeScreen::new(1920, 1080, (0, 0)),
            Recorder::default(),
            Op::new(false),
        );
        let r = fly(
            &mut screen,
            &mut NoTree,
            &mut input,
            &Scripted::new(&[STEP1]),
            &mut op,
            &opts(true),
        )
        .await
        .unwrap();
        assert_eq!(r.outcome, Outcome::Declined);
        assert_eq!(input.0, ["key win+r", "type notepad", "release_all"]);
    }

    #[tokio::test]
    async fn hold_covers_the_next_action_only() {
        let plan = "hold delete \"Delete 1 file for good?\"\nkey shift+delete\nkey delete\ndone";
        let (mut screen, mut input, mut op) = (
            FakeScreen::new(1920, 1080, (0, 0)),
            Recorder::default(),
            Op::new(true),
        );
        fly(
            &mut screen,
            &mut NoTree,
            &mut input,
            &Scripted::new(&[plan]),
            &mut op,
            &opts(true),
        )
        .await
        .unwrap();
        assert_eq!(
            op.asked,
            [
                "delete Delete 1 file for good?",
                "delete Delete for good in this window?"
            ]
        );
    }

    #[tokio::test]
    async fn pixel_targets_map_to_the_desktop() {
        // A 2560x1440 monitor left of the primary is shown to the model at 1280x720.
        let plan = "click @640,360 double\nscroll @0,0 down 2\ndone";
        let (mut screen, mut input, mut op) = (
            FakeScreen::new(2560, 1440, (-2560, 0)),
            Recorder::default(),
            Op::new(true),
        );
        fly(
            &mut screen,
            &mut NoTree,
            &mut input,
            &Scripted::new(&[plan]),
            &mut op,
            &opts(true),
        )
        .await
        .unwrap();
        assert_eq!(
            input.0,
            [
                "move -1280,720",
                "click Left x2",
                "move -2560,0",
                "scroll 0 -2"
            ]
        );
    }

    #[tokio::test]
    async fn dry_run_touches_nothing() {
        let (mut screen, mut input, mut op) = (
            FakeScreen::new(1920, 1080, (0, 0)),
            Recorder::default(),
            Op::new(true),
        );
        let r = fly(
            &mut screen,
            &mut NoTree,
            &mut input,
            &Scripted::new(&[STEP1]),
            &mut op,
            &opts(false),
        )
        .await
        .unwrap();
        assert_eq!(r.outcome, Outcome::DryRun);
        assert!(input.0.is_empty());
    }

    #[tokio::test]
    async fn unparseable_reply_stops_the_flight() {
        let (mut screen, mut input, mut op) = (
            FakeScreen::new(1920, 1080, (0, 0)),
            Recorder::default(),
            Op::new(true),
        );
        let err = fly(
            &mut screen,
            &mut NoTree,
            &mut input,
            &Scripted::new(&["clik e5"]),
            &mut op,
            &opts(true),
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("unknown verb"), "{err}");
        assert!(input.0.is_empty());
    }

    /// A tree whose elements can move or vanish after the first snapshot.
    struct FakeTree {
        snaps: Vec<UiSnapshot>,
        taken: usize,
    }

    impl UiTree for FakeTree {
        fn snapshot(&mut self, _: Duration) -> Result<UiSnapshot> {
            let i = self.taken.min(self.snaps.len() - 1);
            self.taken += 1;
            Ok(self.snaps[i].clone())
        }
    }

    fn el(id: u32, role: &str, name: &str, x: i32) -> UiElement {
        UiElement {
            id,
            role: role.into(),
            name: name.into(),
            bounds: Rect::new(x, 100, 40, 20),
            enabled: true,
            ..UiElement::default()
        }
    }

    fn notepad(elements: Vec<UiElement>) -> UiSnapshot {
        UiSnapshot {
            app: "notepad.exe".into(),
            title: "Untitled - Notepad".into(),
            window: Rect::new(0, 0, 800, 600),
            elements,
            ..UiSnapshot::default()
        }
    }

    /// Checks the request: no image on the tree tier, and the tree in the message.
    struct TreeScripted(Mutex<Vec<&'static str>>, Mutex<Vec<(bool, bool)>>);

    impl Provider for TreeScripted {
        async fn plan(&self, req: &PlanRequest) -> Result<PlanReply> {
            self.1
                .lock()
                .unwrap()
                .push((req.image_jpeg.is_some(), req.user.contains("e1 menuitem")));
            let text = self.0.lock().unwrap().pop().expect("no more replies");
            Ok(PlanReply {
                text: text.into(),
                usage: Usage::default(),
            })
        }
    }

    #[tokio::test]
    async fn rich_trees_fly_by_element_without_a_screenshot() {
        let elements = vec![
            el(1, "menuitem", "File", 0),
            el(2, "menuitem", "Edit", 50),
            el(3, "menuitem", "View", 100),
            el(4, "button", "Settings", 150),
            el(5, "document", "Text editor", 200),
        ];
        let mut tree = FakeTree {
            snaps: vec![notepad(elements)],
            taken: 0,
        };
        let provider = TreeScripted(Mutex::new(vec!["type e5 \"hi\"\ndone"]), Mutex::default());
        let (mut screen, mut input, mut op) = (
            FakeScreen::new(1920, 1080, (0, 0)),
            Recorder::default(),
            Op::new(true),
        );
        let o = FlightOptions {
            tier: TierPolicy::Auto,
            ..opts(true)
        };
        let r = fly(&mut screen, &mut tree, &mut input, &provider, &mut op, &o)
            .await
            .unwrap();
        assert_eq!(r.outcome, Outcome::Done);
        assert_eq!(*provider.1.lock().unwrap(), [(false, true)]);
        // A document: the text goes at its end.
        assert_eq!(
            input.0,
            ["move 220,110", "click Left x1", "key ctrl+end", "type hi"]
        );
    }

    #[tokio::test]
    async fn a_moved_element_is_found_again_and_a_vanished_one_ends_the_batch() {
        let first = notepad(vec![
            el(1, "menuitem", "File", 0),
            el(2, "button", "Save", 300),
        ]);
        // After the first click "Save" moved right; then it is gone.
        let moved = notepad(vec![el(9, "button", "Save", 500)]);
        let gone = notepad(vec![el(1, "menuitem", "File", 0)]);
        let mut tree = FakeTree {
            snaps: vec![first, moved, gone],
            taken: 0,
        };
        let plan = "click e1\nclick e2\nclick e2\nkey ctrl+s";
        let provider = TreeScripted(Mutex::new(vec!["done", plan]), Mutex::default());
        let (mut screen, mut input, mut op) = (
            FakeScreen::new(1920, 1080, (0, 0)),
            Recorder::default(),
            Op::new(true),
        );
        let o = FlightOptions {
            tier: TierPolicy::Both,
            ..opts(true)
        };
        let r = fly(&mut screen, &mut tree, &mut input, &provider, &mut op, &o)
            .await
            .unwrap();
        assert_eq!(r.outcome, Outcome::Done);
        assert_eq!(
            input.0,
            [
                "move 20,110",
                "click Left x1",
                "move 520,110",
                "click Left x1"
            ],
            "the third click found nothing and the batch stopped before ctrl+s"
        );
    }

    #[tokio::test]
    async fn pixel_targets_need_a_screenshot() {
        let elements = (1..=5)
            .map(|i| el(i, "button", "Ok", 50 * i as i32))
            .collect();
        let mut tree = FakeTree {
            snaps: vec![notepad(elements)],
            taken: 0,
        };
        let provider = TreeScripted(Mutex::new(vec!["click @5,5\ndone"]), Mutex::default());
        let (mut screen, mut input, mut op) = (
            FakeScreen::new(1920, 1080, (0, 0)),
            Recorder::default(),
            Op::new(true),
        );
        let o = FlightOptions {
            tier: TierPolicy::Tree,
            ..opts(true)
        };
        fly(&mut screen, &mut tree, &mut input, &provider, &mut op, &o)
            .await
            .unwrap();
        assert!(input.0.is_empty());
    }

    #[tokio::test]
    async fn element_ids_not_in_the_tree_are_skipped() {
        let (mut screen, mut input, mut op) = (
            FakeScreen::new(1920, 1080, (0, 0)),
            Recorder::default(),
            Op::new(true),
        );
        let r = fly(
            &mut screen,
            &mut NoTree,
            &mut input,
            &Scripted::new(&["click e4\ndone"]),
            &mut op,
            &opts(true),
        )
        .await
        .unwrap();
        assert_eq!(r.outcome, Outcome::Done);
        assert!(input.0.is_empty());
    }

    #[tokio::test]
    async fn reflexes_need_no_model_and_risky_ones_go_to_the_planner() {
        let (mut screen, mut input, mut op) = (
            FakeScreen::new(1920, 1080, (0, 0)),
            Recorder::default(),
            Op::new(true),
        );
        let o = FlightOptions {
            reflex: true,
            ..FlightOptions {
                task: "scroll down".into(),
                ..opts(true)
            }
        };
        // No scripted replies: a model call would panic.
        let r = fly(
            &mut screen,
            &mut NoTree,
            &mut input,
            &Scripted::new(&[]),
            &mut op,
            &o,
        )
        .await
        .unwrap();
        assert_eq!(r.outcome, Outcome::Done);
        assert_eq!(input.0, ["scroll 0 -5"]);

        // "click Send" matches an element, but sending is not safe: the planner decides.
        let elements = vec![UiElement {
            id: 1,
            role: "button".into(),
            name: "Send".into(),
            bounds: Rect::new(0, 0, 10, 10),
            enabled: true,
            ..UiElement::default()
        }];
        let mut tree = FakeTree {
            snaps: vec![notepad(elements)],
            taken: 0,
        };
        let o = FlightOptions {
            task: "click Send".into(),
            tier: TierPolicy::Both,
            ..opts(true)
        };
        let provider = TreeScripted(Mutex::new(vec!["done"]), Mutex::default());
        fly(
            &mut screen,
            &mut tree,
            &mut Recorder::default(),
            &provider,
            &mut op,
            &o,
        )
        .await
        .unwrap();
        assert_eq!(provider.1.lock().unwrap().len(), 1, "the planner was asked");
    }

    /// Writes "key tab", then waits until `gate` is notified (or dropped if cancelled).
    struct GatedStream {
        gate: Arc<tokio::sync::Notify>,
        dropped: Arc<std::sync::atomic::AtomicBool>,
        completed: Arc<std::sync::atomic::AtomicBool>,
    }

    impl Provider for GatedStream {
        async fn plan(&self, _: &PlanRequest) -> Result<PlanReply> {
            unreachable!("a live flight streams")
        }

        async fn plan_streaming(
            &self,
            _: &PlanRequest,
            on_line: &(dyn Fn(&str) + Sync),
        ) -> Result<PlanReply> {
            struct DropFlag(Arc<std::sync::atomic::AtomicBool>);
            impl Drop for DropFlag {
                fn drop(&mut self) {
                    self.0.store(true, std::sync::atomic::Ordering::SeqCst);
                }
            }
            let _flag = DropFlag(self.dropped.clone());
            on_line("key tab");
            self.gate.notified().await;
            self.completed
                .store(true, std::sync::atomic::Ordering::SeqCst);
            on_line("done");
            Ok(PlanReply {
                text: "key tab\ndone".into(),
                usage: Usage::default(),
            })
        }
    }

    /// Records keys pressed and optionally notifies a gate when the first key arrives.
    #[derive(Default)]
    struct Timed {
        keys: Vec<Instant>,
        on_key: Option<Arc<tokio::sync::Notify>>,
    }

    impl Injector for Timed {
        fn pointer_move(&mut self, _: Point, _: Motion) -> Result<()> {
            Ok(())
        }
        fn button(&mut self, _: MouseButton, _: bool) -> Result<()> {
            Ok(())
        }
        fn click(&mut self, _: MouseButton, _: u8) -> Result<()> {
            Ok(())
        }
        fn scroll(&mut self, _: i32, _: i32) -> Result<()> {
            Ok(())
        }
        fn type_text(&mut self, _: &str) -> Result<()> {
            Ok(())
        }
        fn key(&mut self, _: &Chord) -> Result<()> {
            self.keys.push(Instant::now());
            if let Some(n) = &self.on_key {
                n.notify_one();
            }
            Ok(())
        }
        fn focus_window(&mut self, _: &str) -> Result<Option<String>> {
            Ok(None)
        }
        fn release_all(&mut self) -> Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn the_first_line_runs_while_the_model_still_writes() {
        let gate = Arc::new(tokio::sync::Notify::new());
        let dropped = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let completed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let provider = GatedStream {
            gate: gate.clone(),
            dropped,
            completed: completed.clone(),
        };
        let (mut screen, mut input, mut op) = (
            FakeScreen::new(800, 600, (0, 0)),
            Timed {
                keys: Vec::new(),
                on_key: Some(gate),
            },
            Op::new(true),
        );
        // The stream blocks until `key()` notifies `gate`; if execution waited for the full
        // reply this would time out instead of completing.
        let r = tokio::time::timeout(
            Duration::from_secs(5),
            fly(
                &mut screen,
                &mut NoTree,
                &mut input,
                &provider,
                &mut op,
                &FlightOptions {
                    tier: TierPolicy::Pixels,
                    ..opts(true)
                },
            ),
        )
        .await
        .expect("first line did not run before the stream finished")
        .unwrap();
        assert_eq!(r.outcome, Outcome::Done);
        assert_eq!(input.keys.len(), 1);
        assert!(completed.load(std::sync::atomic::Ordering::SeqCst));
    }

    /// Takes the controls as soon as asked twice.
    struct Impatient(u32);

    impl Operator for Impatient {
        fn confirm(&mut self, _: &ReviewRequest) -> Option<PhysicalApproval> {
            None
        }
        fn stop_requested(&mut self) -> bool {
            self.0 += 1;
            self.0 > 3
        }
        fn event(&mut self, _: FlightEvent<'_>) {}
    }

    #[tokio::test]
    async fn taking_over_cancels_the_stream() {
        let gate = Arc::new(tokio::sync::Notify::new());
        let dropped = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let completed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let provider = GatedStream {
            gate,
            dropped: dropped.clone(),
            completed: completed.clone(),
        };
        let (mut screen, mut input) = (FakeScreen::new(800, 600, (0, 0)), Timed::default());
        let r = tokio::time::timeout(
            Duration::from_secs(5),
            fly(
                &mut screen,
                &mut NoTree,
                &mut input,
                &provider,
                &mut Impatient(0),
                &FlightOptions {
                    tier: TierPolicy::Pixels,
                    ..opts(true)
                },
            ),
        )
        .await
        .expect("stop did not cancel the stream")
        .unwrap();
        assert_eq!(r.outcome, Outcome::Stopped);
        assert!(dropped.load(std::sync::atomic::Ordering::SeqCst));
        assert!(!completed.load(std::sync::atomic::Ordering::SeqCst));
    }

    struct FlippingTree(std::sync::atomic::AtomicUsize);

    impl UiTree for FlippingTree {
        fn snapshot(&mut self, _: Duration) -> Result<UiSnapshot> {
            let n = self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let is_password = n >= 1;
            Ok(UiSnapshot {
                app: "chrome.exe".into(),
                title: "Sign in".into(),
                window: Rect::new(0, 0, 800, 600),
                elements: vec![
                    UiElement {
                        id: 1,
                        role: "button".into(),
                        name: "Next".into(),
                        bounds: Rect::new(10, 10, 80, 30),
                        enabled: true,
                        ..UiElement::default()
                    },
                    UiElement {
                        id: 2,
                        role: "edit".into(),
                        name: "Field".into(),
                        bounds: Rect::new(10, 60, 200, 30),
                        enabled: true,
                        is_password,
                        ..UiElement::default()
                    },
                ],
                ..UiSnapshot::default()
            })
        }
    }

    struct OneBatch;

    impl Provider for OneBatch {
        async fn plan(&self, _: &PlanRequest) -> Result<PlanReply> {
            Ok(PlanReply {
                text: "click e1\ntype e2 \"hunter2\"\ndone".into(),
                usage: Usage::default(),
            })
        }
    }

    #[tokio::test]
    async fn stale_element_is_re_resolved_before_the_gate() {
        let (mut screen, mut input, mut op) = (
            FakeScreen::new(800, 600, (0, 0)),
            Timed::default(),
            Op::new(false), // decline any hold
        );
        let mut tree = FlippingTree(std::sync::atomic::AtomicUsize::new(0));
        let r = fly(
            &mut screen,
            &mut tree,
            &mut input,
            &OneBatch,
            &mut op,
            &FlightOptions {
                tier: TierPolicy::Tree,
                reflex: false,
                ..opts(true)
            },
        )
        .await
        .unwrap();
        // After `click e1`, e2 turned into a password field, so typing must hold and be declined.
        assert_eq!(r.outcome, Outcome::Declined);
        assert_eq!(op.asked.len(), 1);
        assert!(op.asked[0].starts_with("secret "));
    }

    struct Alternating(std::sync::atomic::AtomicUsize, Arc<Mutex<Vec<String>>>);

    impl Provider for Alternating {
        async fn plan(&self, req: &PlanRequest) -> Result<PlanReply> {
            self.1.lock().unwrap().push(req.user.clone());
            let i = self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let text = if i.is_multiple_of(2) {
                "key tab"
            } else {
                "key shift+tab"
            };
            Ok(PlanReply {
                text: text.into(),
                usage: Usage::default(),
            })
        }
    }

    #[tokio::test]
    async fn oscillation_a_b_a_b_warns_then_stops() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (mut screen, mut input, mut op) = (
            FakeScreen::new(800, 600, (0, 0)),
            Timed::default(),
            Op::new(true),
        );
        let r = fly(
            &mut screen,
            &mut NoTree,
            &mut input,
            &Alternating(std::sync::atomic::AtomicUsize::new(0), seen.clone()),
            &mut op,
            &FlightOptions {
                tier: TierPolicy::Pixels,
                max_steps: 10,
                ..opts(true)
            },
        )
        .await
        .unwrap();
        assert_eq!(r.outcome, Outcome::Stuck);
        let prompts = seen.lock().unwrap();
        assert!(
            prompts
                .iter()
                .any(|p| p.contains("alternating between the same two sets of actions")),
            "expected oscillation warning in model prompt"
        );
    }

    struct ChattyReply;

    impl Provider for ChattyReply {
        async fn plan(&self, _: &PlanRequest) -> Result<PlanReply> {
            Ok(PlanReply {
                text: "Sure, pressing enter now!\nkey enter\ndone".into(),
                usage: Usage::default(),
            })
        }
    }

    #[tokio::test]
    async fn stray_commentary_line_does_not_abort_valid_batch() {
        let (mut screen, mut input, mut op) = (
            FakeScreen::new(800, 600, (0, 0)),
            Timed::default(),
            Op::new(true),
        );
        let r = fly(
            &mut screen,
            &mut NoTree,
            &mut input,
            &ChattyReply,
            &mut op,
            &FlightOptions {
                tier: TierPolicy::Pixels,
                ..opts(true)
            },
        )
        .await
        .unwrap();
        assert_eq!(r.outcome, Outcome::Done);
        assert_eq!(input.keys.len(), 1);
    }

    #[test]
    fn truncated_tree_and_electron_shells_attach_screenshot_in_auto() {
        let rich = (1..=8)
            .map(|i| el(i, "button", "Btn", i as i32 * 20))
            .collect::<Vec<_>>();
        let mut snap = notepad(rich.clone());
        assert_eq!(TierPolicy::Auto.pick(&snap), (false, true, "tree"));

        snap.truncated = true;
        assert_eq!(TierPolicy::Auto.pick(&snap), (true, true, "tree+pixels"));

        snap.truncated = false;
        snap.app = "Code.exe".into();
        assert_eq!(TierPolicy::Auto.pick(&snap), (true, true, "tree+pixels"));
    }

    #[test]
    fn history_compaction_keeps_notes_and_recent_actions() {
        let mut h = vec!["note \"price: 12.50\"".to_string()];
        for i in 1..=10 {
            h.push(format!("click e{i}"));
        }
        let out = compact_history(&h, 4);
        assert_eq!(out[0], "note \"price: 12.50\"");
        assert!(out[1].contains("6 earlier actions omitted"));
        assert_eq!(out.last().map(String::as_str), Some("click e10"));
        assert_eq!(out.len(), 6);
    }
}
