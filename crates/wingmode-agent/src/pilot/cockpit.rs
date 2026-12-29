//! One action line at a time: through the gate, to the input, and the check after it.

use std::time::Duration;

use wingmode_core::{
    Action, Chord, Error, Injector, Key, Motion, MouseButton, Result, RiskClass, TaskOp, UiTree,
    Usage, app_name,
};
use wingmode_safety::{Context, Decision, Gate, Permit, Policy};

use super::guard::Guard;
use super::history::tool_result;
use super::moves::{Aim, execute};
use super::seen::{CLOSED_TITLE, Seen, target_of};
use super::windows::PagesBehind;
use super::{
    FlightEvent, FlightOptions, FlightReport, Operator, Outcome, STOP_POLL, Verdict, sleep_or_stop,
};

/// What the model says before it acts is a word about what comes next, and is out of date once
/// it has acted. A text this long is what the person asked for, whatever comes after.
const PROGRESS_MAX_CHARS: usize = 240;
/// ... and so is what it said last, when this few actions came after it: it told the total,
/// then closed the menu.
const TIDY_UP_ACTIONS: u32 = 2;

/// The line that follows a skipped action in the history.
pub(super) const REST_DROPPED: &str = "(the rest of that reply did not run: plan from this view)";

/// What to do after one action.
pub(super) enum Flow {
    /// On to the next action.
    Next,
    /// The view changed under the plan: stop this batch and look again.
    Look,
    /// The flight is over.
    End(Outcome),
}

/// Everything an action needs while it runs, kept across steps.
pub(super) struct Cockpit<'a, T, I, O> {
    pub tree: &'a mut T,
    pub input: &'a mut I,
    pub op: &'a mut O,
    pub opts: &'a FlightOptions,
    gate: Gate,
    pub guard: Guard,
    pub history: Vec<String>,
    pub executed: u32,
    waypoints: u32,
    /// The current waypoint's text.
    waypoint: String,
    glide: Motion,
    /// The model asked to see the screen next step (`look`).
    pub want_pixels: bool,
    /// The model's sub-task list (`task`): text and whether it is done.
    pub tasks: Vec<(String, bool)>,
    /// What the model told the person, as far as it still stands.
    said: Vec<String>,
    /// The last thing it told the person after doing something, and how many actions had run.
    last_said: Option<(String, u32)>,
    /// What was typed as a password or a code, to keep out of the trace.
    pub secrets: Vec<String>,
    /// The pages in browser windows behind the front one.
    pub(super) pages: Vec<PagesBehind>,
}

/// What stays from one visit of a planning program to the next.
#[derive(Debug, Default)]
pub(super) struct Kept {
    /// What was typed where, and a `hold` line that waits for its action.
    gate: Gate,
    waypoint: String,
    waypoints: u32,
}

impl Kept {
    pub fn new(policy: Policy) -> Self {
        Self {
            gate: Gate::with_policy(policy),
            ..Self::default()
        }
    }

    pub fn set_policy(&mut self, policy: Policy) {
        self.gate.set_policy(policy);
    }
}

impl<'a, T: UiTree, I: Injector, O: Operator> Cockpit<'a, T, I, O> {
    pub fn new(tree: &'a mut T, input: &'a mut I, op: &'a mut O, opts: &'a FlightOptions) -> Self {
        Self::resume(tree, input, op, opts, Kept::new(opts.policy.clone()))
    }

    pub fn resume(
        tree: &'a mut T,
        input: &'a mut I,
        op: &'a mut O,
        opts: &'a FlightOptions,
        kept: Kept,
    ) -> Self {
        Self {
            tree,
            input,
            op,
            opts,
            gate: kept.gate,
            guard: Guard::new(),
            history: Vec::new(),
            executed: 0,
            waypoints: kept.waypoints,
            waypoint: kept.waypoint,
            glide: if opts.glide_ms == 0 {
                Motion::Instant
            } else {
                Motion::Glide { ms: opts.glide_ms }
            },
            want_pixels: false,
            tasks: Vec::new(),
            said: Vec::new(),
            last_said: None,
            secrets: Vec::new(),
            pages: Vec::new(),
        }
    }

    /// Ends this visit and hands over what the next one goes on from.
    pub fn keep(self) -> Kept {
        Kept {
            gate: self.gate,
            waypoint: self.waypoint,
            waypoints: self.waypoints,
        }
    }

    pub fn report(&self, outcome: Outcome, steps: u32, usage: Usage) -> FlightReport {
        let last = self
            .last_said
            .as_ref()
            .filter(|(_, at)| outcome == Outcome::Done && self.executed - at <= TIDY_UP_ACTIONS);
        let answer = match last {
            Some((text, _)) if self.said.is_empty() => text.clone(),
            _ => self.said.join("\n\n"),
        };
        FlightReport {
            outcome,
            steps,
            actions: self.executed,
            usage,
            answer,
        }
    }

    /// The model tells the person something.
    pub fn say(&mut self, text: &str) {
        let text = text.trim();
        self.said.push(text.to_string());
        if self.executed > 0 {
            self.last_said = Some((text.to_string(), self.executed));
        }
        self.op.event(FlightEvent::Say(text));
    }

    /// The model did something, so what it said before is behind.
    fn acted(&mut self) {
        self.executed += 1;
        self.said
            .retain(|s| s.chars().nth(PROGRESS_MAX_CHARS).is_some());
    }

    pub fn stopped(&mut self) -> Result<Flow> {
        self.input.release_all()?;
        Ok(Flow::End(Outcome::Stopped))
    }

    /// The person did not approve at a hold: they said no, or took the controls instead.
    fn no(&mut self) -> Result<Flow> {
        if self.op.stop_requested() {
            return self.stopped();
        }
        self.input.release_all()?;
        Ok(Flow::End(Outcome::Declined))
    }

    /// The person used the mouse or the keyboard: lets go of everything and waits until they
    /// say to go on. Then the plan is out of date, because they may have changed anything.
    fn paused(&mut self, a: &Action) -> Result<Flow> {
        self.input.release_all()?;
        self.op.event(FlightEvent::Skipped {
            action: a,
            why: "paused: you used the mouse or keyboard",
        });
        if self
            .op
            .confirm(&wingmode_safety::ReviewRequest::go_on())
            .is_none()
            || self.op.stop_requested()
        {
            return self.stopped();
        }
        self.history.push(format!(
            "{a}  # interrupted: the person used the mouse or keyboard, then let you go on. Part of it may have happened"
        ));
        self.history.push(REST_DROPPED.into());
        Ok(Flow::Look)
    }

    /// Runs one action line through the gate and the injector.
    pub async fn run(&mut self, a: &Action, seen: &mut Seen) -> Result<Flow> {
        if self.op.stop_requested() {
            return self.stopped();
        }
        match a {
            Action::Done => return Ok(Flow::End(Outcome::Done)),
            Action::Say(text) => self.say(text),
            Action::Task(op) => {
                let mut finished = false;
                match op {
                    TaskOp::Add(text) => self.tasks.push((text.clone(), false)),
                    TaskOp::Done(n) => {
                        if let Some(t) = (*n as usize)
                            .checked_sub(1)
                            .and_then(|i| self.tasks.get_mut(i))
                        {
                            finished = !std::mem::replace(&mut t.1, true);
                        }
                    }
                }
                self.guard.progressed(a.to_string(), finished);
            }
            Action::Note(text) => {
                self.guard.acted = true;
                // A new fact counts as progress; the same note again does not.
                self.guard.did(a);
                self.op.event(FlightEvent::Say(&format!("Noted: {text}")));
                self.history.push(a.to_string());
            }
            Action::Look => {
                self.guard.acted = true;
                self.guard.looked = true;
                self.want_pixels = true;
                self.history.push(a.to_string());
                return Ok(Flow::Look);
            }
            Action::Waypoint(text) => {
                self.waypoints += 1;
                self.waypoint.clone_from(text);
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
                self.guard.acted = true;
                self.history.push(a.to_string());
            }
            Action::Hold { class, question } => {
                // The hold covers the next input action; the gate asks when it comes.
                self.gate.declare(*class, question.clone());
                self.guard.acted = true;
                self.history.push(a.to_string());
            }
            Action::Tool { name, args } => {
                self.guard.acted = true;
                return self.use_tool(a, name, args).await;
            }
            _ => {
                self.guard.acted = true;
                for part in self.parts(a, seen) {
                    match self.input_action(&part, seen)? {
                        Flow::Next => {}
                        f => return Ok(f),
                    }
                }
            }
        }
        Ok(Flow::Next)
    }

    /// Not run, and why. The rest of the reply was planned as if it had, so it does not run
    /// either.
    pub(super) fn skip(&mut self, a: &Action, why: &str) -> Result<Flow> {
        self.op.event(FlightEvent::Skipped { action: a, why });
        self.history.push(format!("{a}  # not done: {why}"));
        self.history.push(REST_DROPPED.into());
        Ok(Flow::Look)
    }

    /// Records an action that ran.
    pub(super) fn ran(&mut self, a: &Action, permit: &Permit, note: String, seen: &mut Seen) {
        seen.stale = true;
        seen.tabbed_from = None;
        self.acted();
        // An approved action is already in the history, as approved.
        if !permit.approved() {
            self.history.push(note);
        }
        self.guard.did(a);
    }

    /// Calls a tool of another program and puts what it returned into the history. The reply
    /// ends there: what follows was written without knowing the result.
    async fn use_tool(&mut self, a: &Action, name: &str, args: &str) -> Result<Flow> {
        if self.op.touched() {
            return self.paused(a);
        }
        let Some(tools) = self.opts.tools.clone() else {
            return self.skip(a, "there are no tools: use the screen");
        };
        let Some(tool) = tools.list().into_iter().find(|t| t.name == name) else {
            return self.skip(a, "there is no tool with that name: use one from the list");
        };
        let permit = match self.gate.authorize_tool(a, tool.trusted) {
            Decision::Go(p) => {
                self.decided(a, None, p.class(), Verdict::Go, "", false);
                p
            }
            Decision::Hold(mut req) => {
                req.mark_shown();
                let Some(yes) = self.op.confirm(&req) else {
                    self.decided(a, None, req.class, Verdict::Declined, &req.why, false);
                    return self.no();
                };
                self.decided(a, None, req.class, Verdict::Approved, &req.why, false);
                self.gate.approve(req, yes)
            }
            Decision::Refuse(why) => {
                self.decided(a, None, RiskClass::Run, Verdict::Refused, &why, false);
                return self.skip(a, &why);
            }
        };
        if !permit.covers(a) {
            return Err(Error::Other(format!("no permit for `{a}`")));
        }
        self.op.event(FlightEvent::Act {
            action: a,
            deed: &a.deed(None, false),
            secret: false,
        });
        let Some(result) = self.unless_stopped(tools.call(name, args)).await else {
            return self.stopped();
        };
        self.guard.did(a);
        match result {
            Ok(text) => {
                self.acted();
                self.history.push(tool_result(a, &text));
            }
            Err(e) => {
                let why = e.to_string();
                self.op.event(FlightEvent::Skipped {
                    action: a,
                    why: &why,
                });
                self.history.push(format!("{a}  # the tool failed: {why}"));
            }
        }
        Ok(Flow::Look)
    }

    /// Tells what the gate or the person decided. `on` is the name of the control it is about,
    /// `secret` that what is typed must not be shown or written down.
    fn decided(
        &mut self,
        action: &Action,
        on: Option<&str>,
        class: RiskClass,
        verdict: Verdict,
        why: &str,
        secret: bool,
    ) {
        if let Action::Type { text, .. } = action
            && secret
        {
            self.secrets.push(text.clone());
        }
        self.op.event(FlightEvent::Gate {
            action,
            deed: &action.deed(on, secret),
            class,
            verdict,
            why,
            secret,
        });
    }

    /// A text with Tabs in it, field by field: what follows a Tab goes to another control, and
    /// the rules want to know which. Any other action as it is.
    fn parts(&mut self, a: &Action, seen: &Seen) -> Vec<Action> {
        let whole = vec![a.clone()];
        let Action::Type { target, text } = a else {
            return whole;
        };
        // Who approves every step sees the text once, not in pieces.
        if !text.contains('\t') || self.opts.policy.ask_always {
            return whole;
        }
        let front = self.input.foreground().unwrap_or_default();
        let mut ctx = Context::new(front.app, front.title);
        ctx.console = front.console;
        ctx.page = seen.snap.page_url().map(str::to_string);
        let field = match target_of(a) {
            Some(id) => seen.snap.get(id).cloned(),
            None => seen.focused(self.tree),
        };
        let field = field.map(|e| seen.judged(&e, &ctx.app));
        if ctx.writes_tabs(field.as_ref()) {
            return whole;
        }
        let mut parts = Vec::new();
        for (i, piece) in text.split('\t').enumerate() {
            if i > 0 {
                parts.push(Action::Key(Chord::new(vec![], Key::Tab)));
            }
            match target.filter(|_| i == 0) {
                // To step on from a field is not to empty it.
                Some(target) if piece.is_empty() => parts.push(Action::Click {
                    target,
                    button: MouseButton::Left,
                    count: 1,
                }),
                target if target.is_some() || !piece.is_empty() => parts.push(Action::Type {
                    target,
                    text: piece.into(),
                }),
                _ => {}
            }
        }
        parts
    }

    fn input_action(&mut self, a: &Action, seen: &mut Seen) -> Result<Flow> {
        if self.op.touched() {
            return self.paused(a);
        }
        // `focus "brave"`: no title has it, but an app does. Bring that app's front window.
        // Rewritten before the gate, so the permit covers the action that really runs; and a
        // private window is left alone before its title is put anywhere.
        let by_app;
        let a = match a {
            Action::Focus(name) => match self.window_called(name) {
                Some((w, _)) if w.private => {
                    let app = app_name(&w.app);
                    return self.skip(a, &format!("{app} is private: Wingmode does not use it"));
                }
                Some((w, false)) => {
                    by_app = Action::Focus(w.title);
                    &by_app
                }
                _ => a,
            },
            _ => a,
        };
        let budget = self.opts.tree_budget;
        let front = self.input.foreground();
        let leaves = matches!(a, Action::Focus(_) | Action::Open(_));
        if let Some(f) = front.as_ref().filter(|f| f.elevated && !leaves) {
            let why = format!(
                "{} runs as administrator, and Windows keeps Wingmode's mouse and keyboard out \
                 of it: the person has to do this step themselves",
                f.app
            );
            return self.skip(a, &why);
        }
        // Find where the action lands BEFORE classifying it, so a stale snapshot in a batch
        // cannot hide a button that changed its name or a field that became a password field.
        // A lookup that failed is as unsafe to plan past as a stale one: a later `key enter`
        // would act on an unknown state.
        let mut landing = match seen.land(self.tree, a, budget) {
            Ok(l) => l,
            Err(e) => return self.skip(a, &e.to_string()),
        };
        let place = match self.place(a, &landing, front.as_ref()) {
            Ok(p) => p,
            Err(why) => return self.skip(a, &why),
        };
        let ctx = seen.context(
            self.tree,
            a,
            &place,
            &landing,
            (&self.waypoint, &self.opts.policy),
            budget,
        );
        if ctx.page_unknown && seen.snap.title == CLOSED_TITLE {
            return self.skip(a, "the page in front is private: Wingmode does not use it");
        }
        let on = ctx.element.as_ref().map(|e| e.name.as_str());
        let permit = match self.gate.authorize(a, &ctx) {
            Decision::Go(p) => {
                self.decided(a, on, p.class(), Verdict::Go, "", p.secret());
                p
            }
            Decision::Hold(mut req) => {
                let keyboard = matches!(a, Action::Key(_) | Action::Type { target: None, .. });
                let had_focus = keyboard.then(|| seen.focused(self.tree)).flatten();
                req.mark_shown();
                let answer = self.op.confirm(&req);
                let verdict = if answer.is_some() {
                    Verdict::Approved
                } else {
                    Verdict::Declined
                };
                self.decided(a, on, req.class, verdict, &req.why, req.secret);
                let Some(yes) = answer else {
                    return self.no();
                };
                // The person said yes to what was on screen then. Make sure it still is.
                let (front, had_focus) = (front.as_ref(), had_focus.as_ref());
                let page = ctx.page.as_deref().filter(|_| !place.behind);
                if !leaves
                    && let Err(why) = self
                        .still_there(a, front, had_focus, &mut landing, seen, page)
                        .and_then(|()| self.same_window(&place, &landing))
                {
                    return self.skip(a, &why);
                }
                // They may have changed their mind in the meantime.
                if self.op.stop_requested() {
                    return self.stopped();
                }
                self.history.push(format!("{a}  # the person approved"));
                self.gate.approve(req, yes)
            }
            Decision::Refuse(why) => {
                // As a secret: what was typed at a place Wingmode keeps out of is not written
                // down.
                self.decided(a, on, RiskClass::Secret, Verdict::Refused, &why, true);
                self.op.event(FlightEvent::Skipped {
                    action: a,
                    why: &why,
                });
                self.history.push(format!("{a}  # refused: {why}"));
                self.history.push(REST_DROPPED.into());
                return Ok(Flow::Look);
            }
        };
        self.op.event(FlightEvent::Act {
            action: a,
            deed: &a.deed(on, permit.secret()),
            secret: permit.secret(),
        });
        if let Action::Open(what) = a {
            return self.open(a, what, &permit, front.as_ref(), seen);
        }
        if let Some(flow) = self.act_natively(a, &permit, &landing, seen) {
            return Ok(flow);
        }
        let steps_on = matches!(a, Action::Key(c) if c.key == Key::Tab);
        let left = steps_on.then(|| seen.focused(self.tree)).flatten();
        let left = left.filter(|e| !ctx.writes_tabs(Some(&seen.judged(e, &ctx.app))));
        // The control is in the window in front, and the mouse presses what is on top.
        if target_of(a).is_some()
            && let Some(app) = self.covered(&landing, front.as_ref())
        {
            let why =
                format!("a window of {app} lies over it: move that one aside, or use the keyboard");
            return self.skip(a, &why);
        }
        // A terminal takes a paste of several lines as several commands, or asks first.
        let paste = !ctx.is_terminal();
        let window = landing.points.last().and_then(|p| self.tree.window_at(*p));
        let aim = Aim {
            a,
            permit: &permit,
            ctx: &ctx,
            landing: &landing,
            seen,
            window: window.map(|w| w.handle),
        };
        let tree = &mut *self.tree;
        let arrived = |p| aim.check(tree, p);
        let result = execute(self.input, &permit, a, &landing, self.glide, paste, arrived);
        seen.stale = true;
        match result {
            Ok(note) => {
                let named = target_of(a).and(landing.element.as_ref());
                let line = match (note, named) {
                    (Some(n), _) => n,
                    (None, Some(e)) => format!("{a}  # {} \"{}\"", e.role, e.name),
                    (None, None) => a.to_string(),
                };
                self.ran(a, &permit, line, seen);
                seen.tabbed_from = left;
                let Some(shows) = self.typed_wrong(a, landing.element.as_ref()) else {
                    return Ok(Flow::Next);
                };
                self.history.push(format!(
                    "(after typing, the field shows \"{shows}\". It adds, changes or cuts text of its own, or the text went elsewhere. Do not type it all again: fix only the difference)"
                ));
                self.history.push(REST_DROPPED.into());
                Ok(Flow::Look)
            }
            Err(e @ (Error::Other(_) | Error::Stale(_))) => self.skip(a, &e.to_string()),
            // The injector stops early at a touch too.
            Err(_) if self.op.touched() && !self.op.stop_requested() => self.paused(a),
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
    pub async fn run_all(&mut self, actions: &[Action], seen: &mut Seen) -> Result<Flow> {
        for a in actions {
            match self.run(a, seen).await? {
                Flow::Next => {}
                f => return Ok(f),
            }
        }
        Ok(Flow::Next)
    }

    /// Awaits `fut`, or `None` if the person takes the controls first.
    pub async fn unless_stopped<F: Future>(&mut self, fut: F) -> Option<F::Output> {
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
