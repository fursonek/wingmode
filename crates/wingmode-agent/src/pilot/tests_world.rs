//! Flights in a small pretend desktop, where the tree and the input are the same world: what
//! is under a point, what has the keyboard, which window is in front.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use wingmode_core::{
    Chord, Error, Foreground, Frame, MonitorId, MonitorInfo, Motion, MouseButton, PlanReply,
    PlanRequest, Point, Rect, ServiceError, Trouble, UiElement, WindowInfo,
};

use super::*;

#[derive(Default)]
pub(super) struct World {
    pub front: Foreground,
    pub snap: UiSnapshot,
    pub windows: Vec<WindowInfo>,
    /// What a live probe finds under any point.
    pub under: Option<UiElement>,
    /// ... and what comes up there once the mouse has moved.
    pub comes_up: Option<UiElement>,
    /// The pages in browser windows, by the window's number.
    pub pages: Vec<(isize, &'static str)>,
    /// The first tries to read the controls that fail.
    pub deaf: u32,
    pub focused: Option<UiElement>,
    /// The file manager opens at one click.
    pub one_click: bool,
    /// The wheel breaks.
    pub jammed: bool,
    /// Where a Tab goes, and how many questions later the app says so.
    pub tab_goes_to: Option<(UiElement, u32)>,
    /// `focus` finds no window.
    pub stays: bool,
    /// Apps `open` can start, and the window each one brings up.
    apps: Vec<(&'static str, Foreground)>,
    can_paste: bool,
    /// Typing puts this in the focused field instead of the text.
    field_shows: Option<&'static str>,
    log: Vec<String>,
}

#[derive(Clone)]
pub(super) struct Desk(Rc<RefCell<World>>);

impl UiTree for Desk {
    fn snapshot(&mut self, _: Duration) -> Result<UiSnapshot> {
        let mut w = self.0.borrow_mut();
        if w.deaf > 0 {
            w.deaf -= 1;
            return Err(Error::Other("no answer in time".into()));
        }
        Ok(w.snap.clone())
    }
    fn windows(&mut self) -> Vec<WindowInfo> {
        self.0.borrow().windows.clone()
    }
    fn window_at(&mut self, p: Point) -> Option<WindowInfo> {
        let w = self.0.borrow();
        let hit = |w: &&WindowInfo| !w.minimized && w.bounds.contains(p);
        w.windows.iter().find(hit).cloned()
    }
    fn pages_in(&mut self, w: &WindowInfo) -> Vec<String> {
        let world = self.0.borrow();
        let there = world.pages.iter().filter(|(at, _)| *at == w.handle);
        there.map(|(_, url)| (*url).into()).collect()
    }
    fn opens_on_click(&mut self) -> bool {
        self.0.borrow().one_click
    }
    fn element_at(&mut self, _: Point) -> Result<Option<UiElement>> {
        Ok(self.0.borrow().under.clone())
    }
    fn focused(&mut self) -> Result<Option<UiElement>> {
        let mut w = self.0.borrow_mut();
        if w.log.last().is_some_and(|l| l == "key tab")
            && let Some((next, later)) = &mut w.tab_goes_to
        {
            if *later == 0 {
                let next = next.clone();
                w.focused = Some(next);
                w.tab_goes_to = None;
            } else {
                *later -= 1;
            }
        }
        Ok(w.focused.clone())
    }
}

impl Desk {
    pub fn new(app: &str, title: &str) -> Self {
        let front = Foreground {
            app: app.into(),
            title: title.into(),
            ..Foreground::default()
        };
        Self(Rc::new(RefCell::new(World {
            snap: UiSnapshot {
                app: app.into(),
                title: title.into(),
                window: Rect::new(0, 0, 800, 600),
                ..UiSnapshot::default()
            },
            front,
            can_paste: true,
            ..World::default()
        })))
    }

    pub fn with(self, f: impl FnOnce(&mut World)) -> Self {
        f(&mut self.0.borrow_mut());
        self
    }

    /// Something changes while a flight is on.
    pub fn change(&self, f: impl FnOnce(&mut World)) {
        f(&mut self.0.borrow_mut());
    }

    pub fn log(&self) -> Vec<String> {
        self.0.borrow().log.clone()
    }

    /// What was done since the last call.
    pub fn take_log(&self) -> Vec<String> {
        std::mem::take(&mut self.0.borrow_mut().log)
    }

    fn note(&self, s: String) -> Result<()> {
        self.0.borrow_mut().log.push(s);
        Ok(())
    }
}

impl Injector for Desk {
    fn pointer_move(&mut self, _: Point, _: Motion) -> Result<()> {
        let mut w = self.0.borrow_mut();
        if let Some(e) = w.comes_up.clone() {
            w.under = Some(e);
        }
        Ok(())
    }
    fn button(&mut self, _: MouseButton, _: bool) -> Result<()> {
        Ok(())
    }
    fn click(&mut self, _: MouseButton, _: u8) -> Result<()> {
        self.note("click".into())
    }
    fn scroll(&mut self, _: i32, _: i32) -> Result<()> {
        if self.0.borrow().jammed {
            return Err(Error::Input("no wheel".into()));
        }
        self.note("scroll".into())
    }
    fn key(&mut self, c: &Chord) -> Result<()> {
        self.note(format!("key {c}"))
    }
    fn type_text(&mut self, t: &str) -> Result<()> {
        let mut w = self.0.borrow_mut();
        let shows = w.field_shows.unwrap_or(t).to_string();
        if let Some(f) = &mut w.focused {
            f.value = Some(shows);
        }
        w.log.push(format!("type {t}"));
        Ok(())
    }
    fn paste_text(&mut self, t: &str) -> Result<bool> {
        let can = self.0.borrow().can_paste;
        if can {
            self.note(format!("paste {}", t.chars().count()))?;
        }
        Ok(can)
    }
    fn open(&mut self, what: &str) -> Result<Option<String>> {
        let mut w = self.0.borrow_mut();
        let Some((name, front)) = w.apps.iter().find(|(n, _)| *n == what).cloned() else {
            return Ok(None);
        };
        w.front = front;
        w.log.push(format!("open {name}"));
        Ok(Some(name.into()))
    }
    fn focus_window(&mut self, q: &str) -> Result<Option<String>> {
        self.note(format!("focus {q}"))?;
        Ok((!self.0.borrow().stays).then(|| q.into()))
    }
    fn release_all(&mut self) -> Result<()> {
        Ok(())
    }
    fn foreground(&mut self) -> Option<Foreground> {
        Some(self.0.borrow().front.clone())
    }
}

/// A white screen, so anything blacked out shows.
pub(super) struct White(MonitorInfo);

impl White {
    pub fn new() -> Self {
        Self(MonitorInfo {
            id: MonitorId(0),
            name: "fake".into(),
            bounds: Rect::new(0, 0, 800, 600),
            scale: 1.0,
            primary: true,
        })
    }
}

impl ScreenSource for White {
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
            width: 800,
            height: 600,
            data: vec![255u8; 800 * 600 * 4].into(),
            dirty: vec![],
        })
    }
}

/// Gives its replies in order and keeps every request.
pub(super) struct Model {
    replies: Mutex<std::collections::VecDeque<Result<&'static str>>>,
    pub asked: Mutex<Vec<PlanRequest>>,
    usage: Usage,
}

impl Model {
    fn new(replies: impl IntoIterator<Item = Result<&'static str>>) -> Self {
        Self {
            replies: Mutex::new(replies.into_iter().collect()),
            asked: Mutex::default(),
            usage: Usage::default(),
        }
    }

    pub fn says(replies: &[&'static str]) -> Self {
        Self::new(replies.iter().map(|r| Ok(*r)))
    }

    pub fn prompt(&self, i: usize) -> String {
        self.asked.lock().unwrap()[i].user.clone()
    }
}

impl Provider for Model {
    async fn plan(&self, req: &PlanRequest) -> Result<PlanReply> {
        self.asked.lock().unwrap().push(req.clone());
        let text = self.replies.lock().unwrap().pop_front().expect("a reply")?;
        Ok(PlanReply {
            text: text.into(),
            usage: self.usage,
        })
    }
}

/// Answers every hold the same way; `on_ask` runs while the card is up.
pub(super) struct Person {
    yes: bool,
    pub asked: Vec<String>,
    pub refused: Vec<String>,
    retries: u32,
    pub on_ask: Option<Box<dyn FnMut()>>,
    /// What the gate said about each action: the deed, and whether it is a secret.
    pub gates: Vec<(String, bool)>,
}

impl Person {
    pub fn new(yes: bool) -> Self {
        Self {
            yes,
            asked: vec![],
            refused: vec![],
            retries: 0,
            on_ask: None,
            gates: vec![],
        }
    }
}

impl Operator for Person {
    fn confirm(&mut self, req: &ReviewRequest) -> Option<PhysicalApproval> {
        self.asked
            .push(format!("{} {}", req.class.as_str(), req.question));
        if let Some(f) = &mut self.on_ask {
            f();
        }
        if !self.yes {
            return None;
        }
        PhysicalApproval::from_press(wingmode_input::PhysicalPress::simulated(), req)
    }
    fn stop_requested(&mut self) -> bool {
        false
    }
    fn touched(&mut self) -> bool {
        false
    }
    fn event(&mut self, ev: FlightEvent<'_>) {
        match ev {
            FlightEvent::Skipped { why, .. } => self.refused.push(why.to_string()),
            FlightEvent::Retry { .. } => self.retries += 1,
            FlightEvent::Gate { deed, secret, .. } => self.gates.push((deed.into(), secret)),
            _ => {}
        }
    }
}

pub(super) fn el(role: &str, name: &str) -> UiElement {
    UiElement {
        id: 1,
        role: role.into(),
        name: name.into(),
        bounds: Rect::new(100, 100, 80, 30),
        enabled: true,
        ..UiElement::default()
    }
}

pub(super) fn opts() -> FlightOptions {
    FlightOptions {
        live: true,
        tier: TierPolicy::Both,
        settle: crate::settle::SettlePolicy::none(),
        glide_ms: 0,
        reflex: false,
        ..FlightOptions::new("a task")
    }
}

pub(super) async fn flight(
    desk: &Desk,
    model: &Model,
    who: &mut Person,
    o: &FlightOptions,
) -> FlightReport {
    let (mut tree, mut input) = (desk.clone(), desk.clone());
    fly(&mut White::new(), &mut tree, &mut input, model, who, o)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_click_by_pixel_on_a_send_button_asks_first() {
    let desk = Desk::new("chrome.exe", "Compose - Google Chrome")
        .with(|w| w.under = Some(el("button", "Send")));
    let mut who = Person::new(false);
    let r = flight(&desk, &Model::says(&["click @140,110"]), &mut who, &opts()).await;
    assert_eq!(r.outcome, Outcome::Declined);
    assert_eq!(who.asked.len(), 1);
    assert!(who.asked[0].starts_with("send "), "{:?}", who.asked);
    assert!(!desk.log().contains(&"click".to_string()));
}

/// What the person asked for reaches them whole, and small talk on the way does not.
#[tokio::test]
async fn the_answer_is_what_still_stands_at_the_end() {
    let desk = Desk::new("notepad.exe", "Untitled - Notepad");
    let answer = async |replies: &[&'static str], live: bool| {
        let o = FlightOptions { live, ..opts() };
        flight(&desk, &Model::says(replies), &mut Person::new(true), &o).await
    };

    // A text in two parts, with its own lines.
    let r = answer(
        &["say \"One.\\n\\nTwo.\"\nsay \"Shall I save it?\"\ndone"],
        true,
    )
    .await;
    assert_eq!(r.answer, "One.\n\nTwo.\n\nShall I save it?");

    // What it said before it acted is behind it...
    let r = answer(
        &["say \"I will copy it\"\nkey ctrl+c\nsay \"Copied.\"\ndone"],
        true,
    )
    .await;
    assert_eq!(r.answer, "Copied.");
    // ... unless it is a whole text.
    let text = "It was the first cold morning of the year, and the harbour lay as still as \
                glass. Nobody had come down yet but the cat, who sat on the last bollard and \
                looked at the water as if it owed her something. Then the bells began, one after \
                another, all over the town.";
    let plan: &'static str =
        format!("say \"{text}\"\nkey ctrl+c\nsay \"Copied too.\"\ndone").leak();
    let r = answer(&[plan], true).await;
    assert_eq!(r.answer, format!("{text}\n\nCopied too."));

    // A preview that is only an answer has nothing left to run; one with a plan has.
    let r = answer(&["say \"It is Tuesday.\"\ndone"], false).await;
    assert_eq!(
        (r.outcome, r.answer.as_str()),
        (Outcome::Done, "It is Tuesday.")
    );
    let r = answer(&["key ctrl+c\ndone"], false).await;
    assert_eq!(r.outcome, Outcome::DryRun);
}

#[tokio::test]
async fn enter_on_a_web_chat_asks_and_in_its_search_does_not() {
    let desk = Desk::new("chrome.exe", "general - Slack - Google Chrome").with(|w| {
        let mut page = el("document", "Slack");
        page.bounds = Rect::new(0, 80, 800, 520);
        page.value = Some("https://app.slack.com/client/T1/C1".into());
        w.snap.elements = vec![page];
        w.focused = Some(el("edit", "Message to general"));
    });
    let mut who = Person::new(true);
    flight(&desk, &Model::says(&["key enter\ndone"]), &mut who, &opts()).await;
    assert_eq!(who.asked, ["send Send from app.slack.com?"]);

    desk.0.borrow_mut().focused = Some(el("combobox", "Search"));
    let mut who = Person::new(true);
    flight(&desk, &Model::says(&["key enter\ndone"]), &mut who, &opts()).await;
    assert!(who.asked.is_empty(), "{:?}", who.asked);
}

#[tokio::test]
async fn an_approval_does_not_carry_over_to_something_else() {
    // While the card is up, the keyboard moves from the message to another field.
    let desk = Desk::new("slack.exe", "general - Slack")
        .with(|w| w.focused = Some(el("edit", "Message to general")));
    let mut who = Person::new(true);
    let moved = desk.clone();
    who.on_ask = Some(Box::new(move || {
        moved.0.borrow_mut().focused = Some(el("edit", "Message to everyone"));
    }));
    flight(
        &desk,
        &Model::says(&["key enter", "done"]),
        &mut who,
        &opts(),
    )
    .await;
    assert!(
        !desk.log().contains(&"key enter".to_string()),
        "{:?}",
        desk.log()
    );
    assert!(
        who.refused[0].contains("the keyboard moved"),
        "{:?}",
        who.refused
    );
}

#[tokio::test]
async fn private_windows_never_reach_the_model() {
    let desk = Desk::new("notepad.exe", "Notes - Notepad").with(|w| {
        w.windows = vec![
            WindowInfo {
                app: "notepad.exe".into(),
                title: "Notes - Notepad".into(),
                front: true,
                bounds: Rect::new(0, 0, 400, 600),
                ..WindowInfo::default()
            },
            WindowInfo {
                app: "keepassxc.exe".into(),
                title: "Bank passwords - KeePassXC".into(),
                bounds: Rect::new(200, 0, 600, 600),
                ..WindowInfo::default()
            },
        ];
    });
    let model = Model::says(&["focus \"KeePassXC\"", "done"]);
    let mut who = Person::new(true);
    flight(&desk, &model, &mut who, &opts()).await;
    let p = model.prompt(0);
    assert!(!p.contains("Bank passwords"), "{p}");
    assert!(p.contains("keepassxc.exe (private"), "{p}");
    assert!(desk.log().is_empty(), "it was not brought forward");

    // Only the part of it that shows is blacked out.
    let (mut tree, mut input) = (desk.clone(), desk.clone());
    let o = opts();
    let view = look::look(&mut cockpit::Cockpit::new(
        &mut tree, &mut input, &mut who, &o,
    ));
    assert_eq!(view.masks, [Rect::new(400, 0, 400, 600)]);
    assert!(view.closed.is_none());
}

#[tokio::test]
async fn a_private_window_in_front_is_not_described() {
    let desk = Desk::new("excel.exe", "Payroll 2026 - Excel")
        .with(|w| w.snap.elements = vec![el("dataitem", "Anna Nowak 12 400")]);
    let model = Model::says(&["key ctrl+c", "done"]);
    let mut who = Person::new(true);
    let o = FlightOptions {
        policy: Policy {
            deny: vec!["payroll".into()],
            ..Policy::default()
        },
        ..opts()
    };
    flight(&desk, &model, &mut who, &o).await;
    let p = model.prompt(0);
    assert!(
        !p.contains("Anna Nowak") && !p.contains("Payroll 2026"),
        "{p}"
    );
    assert!(p.contains("The window in front is private"), "{p}");
    assert!(
        desk.log().is_empty(),
        "no keys went to it: {:?}",
        desk.log()
    );
}

#[tokio::test]
async fn an_administrator_window_is_left_to_the_person() {
    let desk = Desk::new("regedit.exe", "Registry Editor").with(|w| w.front.elevated = true);
    let model = Model::says(&["key f5", "done"]);
    let mut who = Person::new(true);
    flight(&desk, &model, &mut who, &opts()).await;
    assert!(desk.log().is_empty());
    assert!(model.prompt(1).contains("runs as administrator"));
}

#[tokio::test]
async fn opening_an_app_and_typing_into_it_takes_one_reply() {
    let desk = Desk::new("explorer.exe", "Program Manager").with(|w| {
        w.apps = vec![(
            "Notepad",
            Foreground {
                app: "notepad.exe".into(),
                title: "Untitled - Notepad".into(),
                ..Foreground::default()
            },
        )];
    });
    let model = Model::says(&["open \"Notepad\"\ntype \"hello\"\ndone"]);
    let mut who = Person::new(true);
    let r = flight(&desk, &model, &mut who, &opts()).await;
    assert_eq!(r.outcome, Outcome::Done);
    assert_eq!(r.steps, 1);
    assert_eq!(desk.log(), ["open Notepad", "type hello"]);
    assert!(who.asked.is_empty());

    // An app that is not installed ends the batch: nothing is typed into the wrong window.
    let model = Model::says(&["open \"Photoshop\"\ntype \"hello\"", "done"]);
    flight(&desk, &model, &mut who, &opts()).await;
    assert_eq!(desk.log().len(), 2);
    assert!(model.prompt(1).contains("no installed app has that name"));
}

#[tokio::test]
async fn long_text_is_pasted_and_its_last_line_break_is_pressed() {
    let desk = Desk::new("notepad.exe", "Untitled - Notepad");
    let long: &'static str = Box::leak(format!("type \"{}\\n\"\ndone", "a".repeat(400)).into());
    let mut who = Person::new(true);
    flight(&desk, &Model::says(&[long]), &mut who, &opts()).await;
    assert_eq!(desk.log(), ["paste 400", "key enter"]);

    // Where pasting does not work, it is typed.
    let desk = Desk::new("notepad.exe", "Untitled - Notepad").with(|w| w.can_paste = false);
    flight(&desk, &Model::says(&[long]), &mut who, &opts()).await;
    assert!(desk.log()[0].starts_with("type aaaa"));
}

#[tokio::test]
async fn a_field_that_shows_something_else_stops_the_batch() {
    let desk = Desk::new("shop.exe", "Order").with(|w| {
        w.snap.elements = vec![el("edit", "Quantity")];
        w.focused = Some(el("edit", "Quantity"));
        w.field_shows = Some("99");
    });
    let model = Model::says(&["type e1 \"1000\"\nkey tab", "done"]);
    let mut who = Person::new(true);
    flight(&desk, &model, &mut who, &opts()).await;
    assert!(!desk.log().contains(&"key tab".to_string()));
    assert!(model.prompt(1).contains("the field shows \"99\""));

    // A field that only formats the text is fine.
    desk.0.borrow_mut().field_shows = Some("1 000,00 zł");
    let model = Model::says(&["type e1 \"1000\"\nkey tab\ndone"]);
    flight(&desk, &model, &mut who, &opts()).await;
    assert!(desk.log().contains(&"key tab".to_string()));
}

#[tokio::test(start_paused = true)]
async fn a_busy_model_is_asked_again() {
    let desk = Desk::new("notepad.exe", "Untitled - Notepad");
    let busy = || Err(ServiceError::new("Test", Trouble::Busy, "HTTP 529").into());
    let mut who = Person::new(true);
    let r = flight(
        &desk,
        &Model::new([busy(), busy(), Ok("key tab\ndone")]),
        &mut who,
        &opts(),
    )
    .await;
    assert_eq!(r.outcome, Outcome::Done);
    assert_eq!(who.retries, 2);

    // A refused key does not get better by asking again.
    let (mut tree, mut input) = (desk.clone(), desk.clone());
    let err = fly(
        &mut White::new(),
        &mut tree,
        &mut input,
        &Model::new([Err(
            ServiceError::new("Test", Trouble::Key, "HTTP 401").into()
        )]),
        &mut Person::new(true),
        &opts(),
    )
    .await
    .unwrap_err();
    assert_eq!(err.trouble(), Some(Trouble::Key));
}

/// Writes one line, then the connection drops; the next reply is whole.
struct Cut(AtomicU32);

impl Provider for Cut {
    async fn plan(&self, _: &PlanRequest) -> Result<PlanReply> {
        unreachable!("a live flight streams")
    }
    async fn plan_streaming(
        &self,
        req: &PlanRequest,
        on_line: &(dyn Fn(&str) + Sync),
    ) -> Result<PlanReply> {
        if self.0.fetch_add(1, Ordering::SeqCst) == 0 {
            on_line("key tab");
            tokio::task::yield_now().await;
            return Err(ServiceError::new("Test", Trouble::Unreachable, "reset").into());
        }
        assert!(req.user.contains("cut off by the connection"));
        on_line("done");
        Ok(PlanReply::default())
    }
}

#[tokio::test]
async fn a_reply_cut_off_part_way_is_not_run_twice() {
    let desk = Desk::new("notepad.exe", "Untitled - Notepad");
    let (mut tree, mut input) = (desk.clone(), desk.clone());
    let r = fly(
        &mut White::new(),
        &mut tree,
        &mut input,
        &Cut(AtomicU32::new(0)),
        &mut Person::new(true),
        &opts(),
    )
    .await
    .unwrap();
    assert_eq!(r.outcome, Outcome::Done);
    assert_eq!(desk.log(), ["key tab"]);
}

#[tokio::test]
async fn the_spending_limit_ends_the_flight() {
    let desk = Desk::new("notepad.exe", "Untitled - Notepad");
    let mut model = Model::says(&["key tab", "key home", "key end", "key up"]);
    model.usage = Usage {
        input_tokens: 10_000,
        output_tokens: 0,
        cached_input_tokens: 0,
    };
    let o = FlightOptions {
        // One cent a step.
        budget: Some(Budget {
            usd: 0.025,
            price: Price {
                input: 1.0,
                cached_input: 0.1,
                output: 5.0,
            },
        }),
        ..opts()
    };
    let r = flight(&desk, &model, &mut Person::new(true), &o).await;
    assert_eq!(r.outcome, Outcome::OverBudget);
    assert_eq!(r.steps, 3);
}
