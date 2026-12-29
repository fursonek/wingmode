use super::guard::LOOK_LIMIT;
use super::history::{compact_history, loose};
use super::*;
use std::sync::{Arc, Mutex};
use wingmode_core::{
    Chord, Frame, MonitorId, MonitorInfo, Motion, MouseButton, NoTree, PlanReply, PlanRequest,
    Point, Rect, UiElement,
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
struct Recorder(
    Vec<String>,
    /// Breaks off once at this text, as when the person touches the mouse meanwhile.
    Option<&'static str>,
);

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
        if self.1.is_some_and(|b| b == t) {
            self.1 = None;
            self.0.push("broke off".into());
            return Err(wingmode_core::Error::Input(
                "you used the mouse or keyboard".into(),
            ));
        }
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
    /// The person touches the mouse when this many more looks found nothing.
    touch_in: Option<u32>,
}

impl Op {
    fn new(answer: bool) -> Self {
        Self {
            answer,
            asked: vec![],
            waypoints: vec![],
            touch_in: None,
        }
    }
}

impl Operator for Op {
    fn confirm(&mut self, req: &ReviewRequest) -> Option<PhysicalApproval> {
        self.asked
            .push(format!("{} {}", req.class.as_str(), req.question));
        self.touch_in = self.touch_in.filter(|n| *n > 0);
        if !self.answer {
            return None;
        }
        PhysicalApproval::from_press(wingmode_input::PhysicalPress::simulated(), req)
    }
    fn stop_requested(&mut self) -> bool {
        false
    }
    fn touched(&mut self) -> bool {
        match &mut self.touch_in {
            None => false,
            Some(0) => true,
            Some(n) => {
                *n -= 1;
                false
            }
        }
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

const GO_ON: &str = "safe You used the mouse or keyboard. Go on with the task?";

/// One flight in which the person touches the mouse after `looks`, and the text at which the
/// typing breaks off because of it.
async fn touched(
    answer: bool,
    looks: u32,
    breaks: Option<&'static str>,
) -> (Outcome, Vec<String>, Vec<String>) {
    let (mut screen, mut input, mut op) = (
        FakeScreen::new(1920, 1080, (0, 0)),
        Recorder(vec![], breaks),
        Op::new(answer),
    );
    op.touch_in = Some(looks);
    let r = fly(
        &mut screen,
        &mut NoTree,
        &mut input,
        &Scripted::new(&["key win+r\ntype \"notepad\"\nkey enter", STEP2]),
        &mut op,
        &opts(true),
    )
    .await
    .unwrap();
    (r.outcome, input.0, op.asked)
}

#[tokio::test]
async fn a_touch_pauses_and_a_yes_plans_again() {
    // Before the second action: neither it nor the third runs.
    let (end, did, asked) = touched(true, 1, None).await;
    assert_eq!(end, Outcome::Done);
    assert_eq!(did, ["key win+r", "release_all", "type hello"]);
    assert_eq!(asked, [GO_ON]);
    // In the middle of it.
    let (end, did, asked) = touched(true, 2, Some("notepad")).await;
    assert_eq!(end, Outcome::Done);
    assert_eq!(did, ["key win+r", "broke off", "release_all", "type hello"]);
    assert_eq!(asked, [GO_ON]);
}

#[tokio::test]
async fn a_touch_without_a_yes_ends_the_flight() {
    for (looks, breaks) in [(1, None), (2, Some("notepad"))] {
        let (end, did, asked) = touched(false, looks, breaks).await;
        assert_eq!(end, Outcome::Stopped);
        assert_eq!(did.last().unwrap(), "release_all");
        assert!(!did.iter().any(|d| d.starts_with("type")), "{did:?}");
        assert_eq!(asked, [GO_ON]);
    }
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
        &FlightOptions {
            long_edge: 1280,
            ..opts(true)
        },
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
async fn a_model_that_keeps_replying_nonsense_stops_the_flight() {
    let (mut screen, mut input, mut op) = (
        FakeScreen::new(1920, 1080, (0, 0)),
        Recorder::default(),
        Op::new(true),
    );
    let err = fly(
        &mut screen,
        &mut NoTree,
        &mut input,
        &Scripted::new(&["clik e5", "", "clik e5"]),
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

/// A tree that also lists open windows.
struct WindowsTree(FakeTree, Vec<wingmode_core::WindowInfo>);

impl UiTree for WindowsTree {
    fn snapshot(&mut self, budget: Duration) -> Result<UiSnapshot> {
        self.0.snapshot(budget)
    }
    fn windows(&mut self) -> Vec<wingmode_core::WindowInfo> {
        self.1.clone()
    }
}

#[tokio::test]
async fn focus_by_app_name_runs_on_the_windows_title() {
    let mut tree = WindowsTree(
        FakeTree {
            snaps: vec![rich_notepad()],
            taken: 0,
        },
        vec![wingmode_core::WindowInfo {
            app: "notepad.exe".into(),
            title: "*Przepis na pizzę — Notatnik".into(),
            ..wingmode_core::WindowInfo::default()
        }],
    );
    let provider = TreeScripted(
        Mutex::new(vec!["done", "focus \"notepad\""]),
        Mutex::default(),
    );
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
    assert_eq!(r.actions, 1);
    assert!(
        input
            .0
            .contains(&"focus *Przepis na pizzę — Notatnik".to_string()),
        "{:?}",
        input.0
    );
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
    // Replies are taken from the end. The first step always sees the screen; after that a
    // rich tree flies by element ids alone.
    let provider = TreeScripted(Mutex::new(vec!["done", "type e5 \"hi\""]), Mutex::default());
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
    assert_eq!(*provider.1.lock().unwrap(), [(true, true), (false, true)]);
    // A document: the text goes at its end.
    assert_eq!(
        input.0,
        ["move 220,110", "click Left x1", "key ctrl+end", "type hi"]
    );
}

fn rich_notepad() -> UiSnapshot {
    notepad(vec![
        el(1, "menuitem", "File", 0),
        el(2, "menuitem", "Edit", 50),
        el(3, "menuitem", "View", 100),
        el(4, "button", "Settings", 150),
        el(5, "document", "Text editor", 200),
    ])
}

#[tokio::test]
async fn an_app_the_model_had_to_look_at_keeps_its_screenshot() {
    let mut tree = FakeTree {
        snaps: vec![rich_notepad()],
        taken: 0,
    };
    // Replies are taken from the end.
    let provider = TreeScripted(
        Mutex::new(vec![
            "done",
            "type e5 \"c\"",
            "look",
            "type e5 \"b\"",
            "type e5 \"a\"",
        ]),
        Mutex::default(),
    );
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
    assert_eq!(
        *provider.1.lock().unwrap(),
        [
            (true, true),
            (false, true),
            (false, true),
            (true, true),
            (true, true)
        ]
    );
}

#[tokio::test]
async fn looking_over_and_over_ends_the_flight() {
    let mut tree = FakeTree {
        snaps: vec![rich_notepad()],
        taken: 0,
    };
    let provider = TreeScripted(Mutex::new(vec!["look"; 10]), Mutex::default());
    let (mut screen, mut input, mut op) = (
        FakeScreen::new(1920, 1080, (0, 0)),
        Recorder::default(),
        Op::new(true),
    );
    let o = FlightOptions {
        tier: TierPolicy::Auto,
        max_steps: 10,
        ..opts(true)
    };
    let r = fly(&mut screen, &mut tree, &mut input, &provider, &mut op, &o)
        .await
        .unwrap();
    assert_eq!(r.outcome, Outcome::Stuck);
    assert_eq!(r.steps, LOOK_LIMIT);
    assert_eq!(r.actions, 0);
}

#[test]
fn loose_lines_forgive_small_changes() {
    assert_eq!(loose("click @740,190"), loose("click @745,195"));
    assert_ne!(loose("click @740,190"), loose("click @740,400"));
    assert_eq!(loose("key delete"), loose("key backspace"));
    assert_eq!(loose("type e4 \"a@b.com\""), "type e4 \"a@b.com\"");
    assert_eq!(loose("drag @-10,5 @80,90"), "drag @-1,0 @2,2");
}

#[tokio::test]
async fn retrying_with_small_changes_is_still_a_loop() {
    let mut tree = FakeTree {
        snaps: vec![rich_notepad()],
        taken: 0,
    };
    let a = "click @740,190\nkey ctrl+a\nkey delete";
    let b = "click @745,195\nkey ctrl+a\nkey backspace";
    let provider = TreeScripted(Mutex::new(vec![b, a, b, a, b, a]), Mutex::default());
    let (mut screen, mut input, mut op) = (
        FakeScreen::new(1920, 1080, (0, 0)),
        Recorder::default(),
        Op::new(true),
    );
    let o = FlightOptions {
        tier: TierPolicy::Both,
        max_steps: 6,
        ..opts(true)
    };
    let r = fly(&mut screen, &mut tree, &mut input, &provider, &mut op, &o)
        .await
        .unwrap();
    assert_eq!(r.outcome, Outcome::Stuck);
    assert_eq!(r.steps, 3);
}

#[tokio::test]
async fn typing_the_same_text_over_and_over_ends_the_flight() {
    // A field with a fixed "I will" prefix: the model retypes its title each time in a
    // slightly different way.
    let replies = vec![
        "key ctrl+end\ntype e5 \"I will setup and configure\"",
        "key shift+home\ntype e5 \"I will setup and configure\"",
        "key home\ntype e5 \"I will setup and configure\"",
        "key ctrl+a\ntype e5 \"I will setup and configure\"",
        "key end\ntype e5 \"I will setup and configure\"",
        "done",
    ];
    let mut tree = FakeTree {
        snaps: vec![rich_notepad()],
        taken: 0,
    };
    let provider = TreeScripted(
        Mutex::new(replies.into_iter().rev().collect()),
        Mutex::default(),
    );
    let (mut screen, mut input, mut op) = (
        FakeScreen::new(1920, 1080, (0, 0)),
        Recorder::default(),
        Op::new(true),
    );
    let trace = std::env::temp_dir().join(format!("wm-retype-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&trace);
    let o = FlightOptions {
        tier: TierPolicy::Both,
        max_steps: 10,
        trace: Some(trace.clone()),
        ..opts(true)
    };
    let r = fly(&mut screen, &mut tree, &mut input, &provider, &mut op, &o)
        .await
        .unwrap();
    assert_eq!(r.outcome, Outcome::Stuck);
    assert_eq!(r.steps, 5);
    // The warning reached the model before the flight ended, and the trace has it.
    let step4 = std::fs::read_to_string(trace.join("step-04.json")).unwrap();
    assert!(step4.contains("typed the same text 3 times"), "{step4}");
    assert!(step4.contains("\"reply\""));
    assert!(trace.join("step-01.jpg").exists());
    let end = std::fs::read_to_string(trace.join("end.json")).unwrap();
    assert!(end.contains("Stuck"), "{end}");
    let _ = std::fs::remove_dir_all(&trace);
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
    let provider = TreeScripted(
        // The skipped line ends the batch; the next reply finishes.
        Mutex::new(vec!["done", "click @5,5\ndone"]),
        Mutex::default(),
    );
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
        &Scripted::new(&["click e4\ndone", "done"]),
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
    fn touched(&mut self) -> bool {
        false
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
