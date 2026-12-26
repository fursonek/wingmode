//! One step after another: look, ask the model, run its lines as they stream in, settle.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use wingmode_core::{
    Action, Error, Injector, PlanReply, PlanRequest, Provider, Result, RiskClass, ScreenSource,
    UiSnapshot, UiTree, Usage, windows_text,
};
use wingmode_models::{parse_plan, prompt};
use wingmode_safety::lists::BROWSERS;

use super::cockpit::{Cockpit, Flow};
use super::history::{MAX_HISTORY_ENTRIES, board, compact_history};
use super::look::{LOOK_LONG_EDGE, View, look, picture};
use super::seen::{Place, Seen, is_secret, needs_focus, target_of};
use super::{
    FlightEvent, FlightOptions, FlightReport, Operator, Outcome, STOP_POLL, TierPolicy,
    sleep_or_stop,
};
use crate::trace::{Trace, without};

/// One-line Bangla+English hint added per step (only when Bangla STT + preference are active),
/// so the cached system prompt stays byte-stable and European 25 is unaffected.
const BANGLA_HINT: &str = "Preferred spoken languages: Bangla and English. The task may mix both languages, \
transliterate English into Bengali (e.g. ফাইল এক্সপ্লোরার = File Explorer), split English words across \
Bengali and Latin letters (e.g. কmপলিট = complete), or romanize Bengali inside English (e.g. kore dao / \
cordae = করে দাও). Interpret such speech errors as Bangla or English, never as Hindi or another similar language.";

/// Pauses before asking a model that did not answer again.
const RETRY_PAUSES: [Duration; 3] = [
    Duration::from_millis(600),
    Duration::from_secs(2),
    Duration::from_secs(5),
];
/// The outcome of asking the model for one step.
struct Answer {
    flow: Flow,
    /// Every action line it wrote, run or not.
    actions: Vec<Action>,
    reply: Option<PlanReply>,
    /// From the request to the first complete action line.
    first_line: Option<Duration>,
    /// The first line that could not be read.
    unreadable: Option<String>,
    /// The raw lines, for the trace.
    raw: Vec<String>,
    took: Duration,
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn fly_steps<S, T, I, P, O>(
    screen: &mut S,
    tree: &mut T,
    input: &mut I,
    provider: &P,
    op: &mut O,
    opts: &FlightOptions,
    system: &str,
    trace: &Trace,
) -> Result<FlightReport>
where
    S: ScreenSource,
    T: UiTree,
    I: Injector,
    P: Provider + Sync,
    O: Operator,
{
    let mut c = Cockpit::new(tree, input, op, opts);
    let mut usage = Usage::default();
    // Apps the model had to look at: their tree was not enough, so they keep the screenshot.
    let mut pixel_apps: Vec<String> = Vec::new();
    let mut prev_front: Option<(String, String)> = None;

    for step in 1..=opts.max_steps {
        if c.op.stop_requested() {
            c.input.release_all()?;
            return Ok(c.report(Outcome::Stopped, step - 1, usage));
        }
        c.op.event(FlightEvent::Step { n: step });
        if let Some(why) = c.guard.between_steps(&mut c.history) {
            c.op.event(FlightEvent::Say(why));
            c.input.release_all()?;
            return Ok(c.report(Outcome::Stuck, step - 1, usage));
        }
        if let Some(b) = opts.budget
            && b.price.cost(usage) >= b.usd
        {
            c.op.event(FlightEvent::Say(&format!(
                "Stopped: this flight reached its spending limit of ${:.2}.",
                b.usd
            )));
            c.input.release_all()?;
            return Ok(c.report(Outcome::OverBudget, step - 1, usage));
        }

        // Tier 0: a request simple enough for no model at all, if every action is safe. Some
        // are simple enough not to look first either.
        let tier0 = step == 1 && opts.reflex;
        let mut reflex = if tier0 { blind_reflex(&mut c) } else { None };
        let view = match reflex {
            Some(_) => View::default(),
            None => look(&mut c),
        };
        if tier0 && reflex.is_none() && view.closed.is_none() {
            reflex = safe_reflex(&mut c, &view.snap);
        }
        if let Some(acts) = reflex {
            c.op.event(FlightEvent::Tier("reflex"));
            c.op.event(FlightEvent::Planned {
                actions: &acts,
                deeds: &in_words(&acts, &view.snap),
                usage: Usage::default(),
                encode: Duration::ZERO,
                model: Duration::ZERO,
                first_line: None,
                tier: "reflex",
            });
            trace.step(
                step,
                &serde_json::json!({
                    "step": step,
                    "tier": "reflex",
                    "actions": acts.iter().map(ToString::to_string).collect::<Vec<_>>(),
                }),
            );
            if !opts.live {
                return Ok(c.report(Outcome::DryRun, step, usage));
            }
            let mut seen = Seen::listed(view.snap);
            if let Flow::End(outcome) = c.run_all(&acts, &mut seen).await? {
                return Ok(c.report(outcome, step, usage));
            }
        } else {
            let asked = std::mem::take(&mut c.want_pixels);
            let app = view.snap.app.clone();
            if asked && !app.is_empty() && !pixel_apps.contains(&app) {
                pixel_apps.push(app.clone());
            }
            // Once the model had to look at an app, its tree alone did not do: keep the
            // screenshot for that app for the rest of the flight.
            let keep = !app.is_empty() && pixel_apps.contains(&app);
            // The first step always sees the screen: what is where, before any plan.
            let first = step == 1 && !matches!(opts.tier, TierPolicy::Tree);
            let (send_image, send_tree, tier) = if asked || keep || first {
                let has_tree = !view.snap.elements.is_empty() && opts.tier != TierPolicy::Pixels;
                (
                    true,
                    has_tree,
                    if has_tree { "tree+pixels" } else { "pixels" },
                )
            } else {
                opts.tier.pick(&view.snap)
            };
            c.op.event(FlightEvent::Tier(tier));

            let t = Instant::now();
            let picture = if send_image {
                let sharp = if asked || keep {
                    opts.long_edge.max(LOOK_LONG_EDGE)
                } else {
                    opts.long_edge
                };
                match picture(&mut c, screen, &view, first, sharp).await {
                    Ok(Some(p)) => Some(p),
                    Ok(None) => {
                        c.input.release_all()?;
                        return Ok(c.report(Outcome::Stopped, step - 1, usage));
                    }
                    // With a tree the step can go on without the picture.
                    Err(e) if send_tree => {
                        tracing::warn!("no screenshot this step: {e}");
                        None
                    }
                    Err(e) => return Err(e),
                }
            } else {
                None
            };
            let encode = t.elapsed();
            let thousandths = provider.points_in_thousandths();
            let (img, all_monitors) = match picture {
                Some((mut img, all)) => {
                    img.thousandths = thousandths;
                    (Some(img), all)
                }
                None => (None, false),
            };

            let tree_text = send_tree.then(|| view.snap.compact());
            let mut user = prompt::user_message(
                &opts.task,
                step,
                opts.max_steps,
                prompt::View {
                    image: img.as_ref().map(|i| (i.width, i.height)),
                    tree: tree_text.as_deref(),
                    board: &board(&opts.earlier, &c.tasks),
                    windows: &windows_text(&view.windows),
                    all_monitors,
                    thousandths,
                },
                &compact_history(&c.history, MAX_HISTORY_ENTRIES),
            );
            if opts.prefer_bangla {
                user.push_str("\n\n");
                user.push_str(BANGLA_HINT);
            }
            let req = PlanRequest {
                system: system.to_string(),
                user,
                image_jpeg: img.as_ref().map(|i| i.jpeg.clone()),
                max_tokens: opts.max_tokens,
            };
            if let Some(jpeg) = &req.image_jpeg {
                trace.image(step, jpeg);
            }
            let img_size = img.as_ref().map(|i| [i.width, i.height]);
            let mut seen = Seen {
                overview: all_monitors,
                img,
                snap: view.snap,
                stale: false,
                at: Instant::now(),
                tabbed_from: None,
            };
            let hist_from = c.history.len();

            let answer = if opts.live {
                ask_and_run(&mut c, provider, &req, &mut seen).await?
            } else {
                preview(&mut c, provider, &req).await?
            };
            // A reply that was cut short comes without its bill, and is paid for all the same.
            let spent = match &answer.reply {
                Some(r) => r.usage,
                None => estimate(&req, img_size, &answer.raw),
            };
            usage.add(spent);

            let flow = settle_reply(&mut c, &answer)?;
            if trace.is_on() {
                // A line that did not run any more may hold a password too.
                for a in &answer.actions {
                    if let Action::Type { text, .. } = a
                        && target_of(a)
                            .and_then(|id| seen.snap.get(id))
                            .is_some_and(is_secret)
                    {
                        c.secrets.push(text.clone());
                    }
                }
                let ran: &[String] = if opts.live { &c.guard.step_lines } else { &[] };
                trace.step(
                    step,
                    &without(&c.secrets, serde_json::json!({
                        "step": step,
                        "tier": tier,
                        "app": app,
                        "image": img_size,
                        "all_monitors": all_monitors,
                        "encode_ms": encode.as_millis() as u64,
                        "model_ms": answer.took.as_millis() as u64,
                        "first_line_ms": answer.first_line.map(|d| d.as_millis() as u64),
                        "usage": spent,
                        "prompt": req.user,
                        "reply": answer
                            .reply
                            .as_ref()
                            .map_or_else(|| answer.raw.join("\n"), |r| r.text.clone()),
                        "parse_error": answer.unreadable,
                        "actions": answer.actions.iter().map(ToString::to_string).collect::<Vec<_>>(),
                        "ran": ran,
                        "notes": c.history.get(hist_from..).unwrap_or_default(),
                        "flow": match &flow {
                            Flow::Next => "next".to_string(),
                            Flow::Look => "look".to_string(),
                            Flow::End(o) => format!("end: {o:?}"),
                        },
                    })),
                );
            }
            tracing::info!(
                step,
                tier,
                uia_ms = seen.snap.took_ms,
                encode_ms = encode.as_millis() as u64,
                first_line_ms = answer.first_line.map(|d| d.as_millis() as u64),
                model_ms = answer.took.as_millis() as u64,
                "step timing"
            );
            c.op.event(FlightEvent::Planned {
                actions: &answer.actions,
                deeds: &in_words(&answer.actions, &seen.snap),
                usage: spent,
                encode,
                model: answer.took,
                first_line: answer.first_line,
                tier,
            });
            if let Flow::End(outcome) = flow {
                let steps = if outcome == Outcome::Stopped && answer.actions.is_empty() {
                    step - 1
                } else {
                    step
                };
                return Ok(c.report(outcome, steps, usage));
            }
        }

        let settled = crate::settle::settle(screen, opts.settle, || c.op.stop_requested())
            .unwrap_or_else(|e| {
                // The next look waits for the screen to come back.
                tracing::warn!("could not watch the screen settle: {e}");
                crate::settle::Settled {
                    waited: Duration::ZERO,
                    changes: 1,
                    hit_ceiling: false,
                    stopped: false,
                }
            });
        tracing::debug!(
            ms = settled.waited.as_millis() as u64,
            changes = settled.changes,
            ceiling = settled.hit_ceiling,
            "screen settled"
        );
        if settled.stopped {
            c.input.release_all()?;
            return Ok(c.report(Outcome::Stopped, step, usage));
        }
        let front = c.input.foreground().map(|f| (f.app, f.title));
        let changed = settled.changes > 0 || front != prev_front;
        prev_front = front;
        if let Some(why) = c.guard.after_settle(changed, &mut c.history) {
            c.op.event(FlightEvent::Say(why));
            c.input.release_all()?;
            return Ok(c.report(Outcome::Stuck, step, usage));
        }
    }
    Ok(c.report(Outcome::MaxSteps, opts.max_steps, usage))
}

/// About what a request cost when the reply that carries the bill never came: four letters of
/// text make a token, and so do 750 pixels.
fn estimate(req: &PlanRequest, image: Option<[u32; 2]>, lines: &[String]) -> Usage {
    let text = |s: &str| s.chars().count() as u64 / 4;
    let pixels = image.map_or(0, |[w, h]| u64::from(w) * u64::from(h) / 750);
    Usage {
        input_tokens: text(&req.system) + text(&req.user) + pixels,
        output_tokens: lines.iter().map(|l| text(l) + 1).sum(),
        cached_input_tokens: 0,
    }
}

/// The task as a reflex that only needs to know which window is in front: scrolling, most
/// shortcuts, opening an app. Reading an app's controls first would take longer than doing it.
fn blind_reflex<T: UiTree, I: Injector, O: Operator>(
    c: &mut Cockpit<'_, T, I, O>,
) -> Option<Vec<Action>> {
    let front = c.input.foreground()?;
    // In a browser the rules go by the page's address, and that has to be read.
    if c.opts.policy.hides(&front.app, &front.title) || BROWSERS.contains(&front.app.as_str()) {
        return None;
    }
    let acts = safe_reflex(c, &UiSnapshot::default())?;
    let blind = |a: &Action| match a {
        Action::Scroll { target, .. } => target.is_none(),
        Action::Key(_) => !needs_focus(a),
        Action::Open(_) | Action::Done => true,
        _ => false,
    };
    acts.iter().all(blind).then_some(acts)
}

/// The task as a reflex, when it is one and the gate would let every part of it through.
fn safe_reflex<T: UiTree, I: Injector, O: Operator>(
    c: &mut Cockpit<'_, T, I, O>,
    snap: &UiSnapshot,
) -> Option<Vec<Action>> {
    let mut acts = crate::reflex::reflex(&c.opts.task, snap)?;
    let seen = Seen::listed(snap.clone());
    let front = Place::front(c.input.foreground().as_ref());
    let budget = c.opts.tree_budget;
    let safe = acts.iter().all(|a| {
        let Ok(l) = seen.land(c.tree, a, budget) else {
            return false;
        };
        let rules = ("", &c.opts.policy);
        let ctx = seen.context(c.tree, a, &front, &l, rules, budget);
        let r = wingmode_safety::classify(a, &ctx);
        r.class == RiskClass::Safe && !r.refuse
    });
    if !safe {
        return None;
    }
    acts.push(Action::Done);
    Some(acts)
}

/// A preview: the whole plan, shown, nothing run.
async fn preview<T: UiTree, I: Injector, P: Provider, O: Operator>(
    c: &mut Cockpit<'_, T, I, O>,
    provider: &P,
    req: &PlanRequest,
) -> Result<Answer> {
    let t = Instant::now();
    let mut answer = Answer {
        flow: Flow::End(Outcome::DryRun),
        actions: Vec::new(),
        reply: None,
        first_line: None,
        unreadable: None,
        raw: Vec::new(),
        took: Duration::ZERO,
    };
    let mut attempt = 0;
    let reply = loop {
        let Some(reply) = c.unless_stopped(provider.plan(req)).await else {
            answer.flow = c.stopped()?;
            return Ok(answer);
        };
        match reply {
            Ok(r) => break r,
            Err(e) => {
                if !retry(c, &mut attempt, e).await? {
                    answer.flow = c.stopped()?;
                    return Ok(answer);
                }
            }
        }
    };
    answer.actions = parse_plan(&reply.text).map_err(|e| Error::Parse(e.to_string()))?;
    if answer.actions.is_empty() {
        return Err(Error::Parse(
            "the model replied with no action lines".into(),
        ));
    }
    for a in &answer.actions {
        if let Action::Say(text) = a {
            c.say(text);
        }
    }
    // A plan that touches nothing and is finished is no plan: the person has their answer.
    let only_words = |a: &Action| {
        matches!(
            a,
            Action::Say(_) | Action::Note(_) | Action::Task(_) | Action::Waypoint(_) | Action::Done
        )
    };
    if answer.actions.contains(&Action::Done) && answer.actions.iter().all(only_words) {
        answer.flow = Flow::End(Outcome::Done);
    }
    answer.reply = Some(reply);
    answer.took = t.elapsed();
    Ok(answer)
}

/// After a failed request: waits and returns `true` to ask again, `false` when the person
/// stopped the flight, or the error when asking again will not help.
async fn retry<T: UiTree, I: Injector, O: Operator>(
    c: &mut Cockpit<'_, T, I, O>,
    attempt: &mut u32,
    e: Error,
) -> Result<bool> {
    let pause = RETRY_PAUSES.get(*attempt as usize).copied();
    let (Error::Service(s), Some(pause)) = (&e, pause) else {
        return Err(e);
    };
    if !s.is_transient() {
        return Err(e);
    }
    *attempt += 1;
    tracing::warn!(attempt = *attempt, detail = %s.detail, "the model did not answer, trying again");
    c.op.event(FlightEvent::Retry {
        attempt: *attempt,
        why: &s.text,
    });
    Ok(!sleep_or_stop(c.op, pause).await)
}

/// A plan for a person to read, with the names of the controls it is about.
fn in_words(actions: &[Action], snap: &UiSnapshot) -> Vec<String> {
    let words = |a: &Action| {
        let on = target_of(a).and_then(|id| snap.get(id));
        a.deed(on.map(|e| e.name.as_str()), on.is_some_and(is_secret))
    };
    actions.iter().map(words).collect()
}

/// Live: runs each line of the reply as it streams in. The person can take the controls at any
/// moment; leaving the loop drops the stream, which cancels the request.
async fn ask_and_run<T: UiTree, I: Injector, P: Provider + Sync, O: Operator>(
    c: &mut Cockpit<'_, T, I, O>,
    provider: &P,
    req: &PlanRequest,
    seen: &mut Seen,
) -> Result<Answer> {
    let t = Instant::now();
    let mut answer = Answer {
        flow: Flow::Next,
        actions: Vec::new(),
        reply: None,
        first_line: None,
        unreadable: None,
        raw: Vec::new(),
        took: Duration::ZERO,
    };
    let mut attempt = 0;
    loop {
        match stream_once(c, provider, req, seen, &mut answer, t).await {
            Ok(()) => break,
            // Nothing ran yet: the same question can be asked again.
            Err(e) if answer.raw.is_empty() => {
                if !retry(c, &mut attempt, e).await? {
                    answer.flow = c.stopped()?;
                    break;
                }
            }
            // The reply broke off part way: go on from what the screen shows now.
            Err(e) if e.is_transient() => {
                tracing::warn!("the reply broke off: {e}");
                c.history.push(
                    "(your last reply was cut off by the connection: plan from this view)".into(),
                );
                answer.flow = Flow::Look;
                break;
            }
            Err(e) => return Err(e),
        }
    }
    answer.took = t.elapsed();
    Ok(answer)
}

async fn stream_once<T: UiTree, I: Injector, P: Provider + Sync, O: Operator>(
    c: &mut Cockpit<'_, T, I, O>,
    provider: &P,
    req: &PlanRequest,
    seen: &mut Seen,
    answer: &mut Answer,
    t: Instant,
) -> Result<()> {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    let on_line = move |l: &str| {
        let _ = tx.send(l.to_string());
    };
    let mut plan = std::pin::pin!(provider.plan_streaming(req, &on_line));
    let mut pending = VecDeque::new();
    loop {
        while let Some(line) = pending.pop_front().or_else(|| rx.try_recv().ok()) {
            answer.raw.push(line.clone());
            if answer.unreadable.is_some() {
                // Lines after a broken one were planned around it: do not run them.
                continue;
            }
            let acts = match parse_plan(&line) {
                Ok(a) => a,
                Err(e) => {
                    // Commentary is already skipped by the parser, so this is a broken action
                    // line. Running what follows it (often `key enter`) would act on a state
                    // the plan did not reach.
                    tracing::warn!(line = %line, error = %e, "unreadable action line");
                    answer.unreadable = Some(e.to_string());
                    continue;
                }
            };
            for a in acts {
                answer.first_line.get_or_insert_with(|| t.elapsed());
                answer.actions.push(a.clone());
                match c.run(&a, seen).await? {
                    Flow::Next => {}
                    f => {
                        answer.flow = f;
                        return Ok(());
                    }
                }
            }
        }
        if answer.reply.is_some() {
            return Ok(());
        }
        tokio::select! {
            // Lines first: one that arrived before the connection broke still counts.
            biased;
            Some(line) = rx.recv() => pending.push_back(line),
            r = &mut plan => answer.reply = Some(r?),
            () = tokio::time::sleep(STOP_POLL) => {
                if c.op.stop_requested() {
                    answer.flow = c.stopped()?;
                    return Ok(());
                }
            }
        }
    }
}

/// What the reply means for the flight: a line that could not be read, or no action at all,
/// goes back to the model a couple of times before it ends the flight.
fn settle_reply<T: UiTree, I: Injector, O: Operator>(
    c: &mut Cockpit<'_, T, I, O>,
    answer: &Answer,
) -> Result<Flow> {
    let flow = match &answer.flow {
        Flow::Next => Flow::Next,
        Flow::Look => return Ok(Flow::Look),
        Flow::End(o) => return Ok(Flow::End(o.clone())),
    };
    if !answer.actions.is_empty() {
        c.guard.good_reply();
        if let Some(e) = &answer.unreadable {
            c.history.push(format!(
                "(could not read a line: {e}. Nothing after it ran: plan from this view)"
            ));
        }
        return Ok(flow);
    }
    let why = answer
        .unreadable
        .clone()
        .unwrap_or_else(|| "the model replied with no action lines".into());
    if !c.guard.bad_reply() {
        return Err(Error::Parse(why));
    }
    c.history.push(format!(
        "(your last reply could not be used: {why}. Reply with bare action lines only, one per line, from the grammar)"
    ));
    Ok(Flow::Look)
}
