//! What the model was shown this step, and how its targets map to the desktop.

use std::time::{Duration, Instant};

use wingmode_core::{
    Action, Error, Foreground, Key, Modifier, Point, Result, Target, UiElement, UiSnapshot, UiTree,
};
use wingmode_safety::lists::{BROWSERS, EDITORS};
use wingmode_safety::{Context, Element, Policy, is_plain_answer};
use wingmode_vision::EncodedImage;

/// Cap on looking elements up again in the middle of a batch, so a stalled app cannot freeze
/// it.
pub(super) const RERUN_TREE_BUDGET: Duration = Duration::from_millis(1200);

/// Longest wait for the keyboard to have moved on after a Tab.
const TAB_TAKES: Duration = Duration::from_millis(200);

/// How long the words of a dialog in a view are taken for what it says now.
const FRESH: Duration = Duration::from_millis(1500);

/// The title a view of a closed window carries: a private one, or Wingmode's own. No window has
/// it, so the rules read the window itself before anything happens in it.
pub(super) const CLOSED_TITLE: &str = "(private)";

pub(super) struct Seen {
    pub img: Option<EncodedImage>,
    /// `img` is the small all-monitors overview: for finding windows, not for clicking.
    pub overview: bool,
    pub snap: UiSnapshot,
    /// An input action ran since `snap` was taken, so element bounds may have moved.
    pub stale: bool,
    pub at: Instant,
    /// What had the keyboard before a Tab that just ran.
    pub tabbed_from: Option<UiElement>,
}

/// Everything `a` points at, in order.
fn targets(a: &Action) -> Vec<Target> {
    match a {
        Action::Click { target, .. } => vec![*target],
        Action::Type { target, .. } | Action::Scroll { target, .. } => {
            target.iter().copied().collect()
        }
        Action::Drag { from, to } => vec![*from, *to],
        _ => vec![],
    }
}

/// The element id a click, a scroll or typing names, if any.
pub(super) fn target_of(a: &Action) -> Option<u32> {
    match targets(a).as_slice() {
        [Target::Element(id)] => Some(*id),
        _ => None,
    }
}

/// Where an action lands.
#[derive(Debug, Default)]
pub(super) struct Landing {
    /// Its targets as desktop points.
    pub points: Vec<Point>,
    /// The element it names, or what is on screen under its (last) point.
    pub element: Option<UiElement>,
    /// What a drag starts on.
    pub from: Option<UiElement>,
}

impl Seen {
    /// A view without a picture.
    pub fn listed(snap: UiSnapshot) -> Self {
        Self {
            img: None,
            overview: false,
            snap,
            stale: false,
            at: Instant::now(),
            tabbed_from: None,
        }
    }

    /// Whether the view was taken a while ago: a dialog may have come up or changed since.
    pub fn is_old(&self) -> bool {
        self.stale || self.at.elapsed() > FRESH
    }

    /// A control as the safety rules see it, in a window of `app`.
    pub fn judged(&self, e: &UiElement, app: &str) -> Element {
        judged(e, !BROWSERS.contains(&app) || self.snap.in_page(e))
    }

    fn element<T: UiTree>(&self, tree: &mut T, id: u32, budget: Duration) -> Result<UiElement> {
        let old = self
            .snap
            .get(id)
            .cloned()
            .ok_or_else(|| Error::Other(format!("e{id} is not in this step's tree")))?;
        if !self.stale {
            return Ok(old);
        }
        // The screen changed since the snapshot: find the same element again.
        let fresh = tree.snapshot(budget.min(RERUN_TREE_BUDGET))?;
        fresh.find_again(&old).cloned().ok_or_else(|| {
            Error::Stale(format!(
                "e{id} {} \"{}\" is gone after the last action",
                old.role, old.name
            ))
        })
    }

    /// Finds where `a` lands. Element targets are looked up again when the screen changed
    /// since the plan, so a button that turned into another one is judged as what it is now.
    pub fn land<T: UiTree>(&self, tree: &mut T, a: &Action, budget: Duration) -> Result<Landing> {
        let mut l = Landing::default();
        for t in targets(a) {
            if let Some(p) = l.points.last().copied() {
                l.from = l.element.take().or_else(|| self.under(tree, p));
            }
            match t {
                Target::Pixel(_) if self.overview => {
                    return Err(Error::Other(
                        "the all-monitors overview is too small to click on: focus the window \
                         you need, then click on its sharp screenshot"
                            .into(),
                    ));
                }
                Target::Pixel(p) => {
                    let p = self.img.as_ref().map(|i| i.to_desktop(p)).ok_or_else(|| {
                        Error::Other("no screenshot this step: use element ids".into())
                    })?;
                    l.points.push(p);
                    l.element = None;
                }
                Target::Element(id) => {
                    let e = self.element(tree, id, budget)?;
                    let p = e.center();
                    l.points.push(p);
                    // A press on the words of a button is a press on the button.
                    let around = |c: &UiElement| {
                        presses(c) && c.bounds.contains(p) && c.bounds.area() >= e.bounds.area()
                    };
                    let whole = (!e.actionable() && !matches!(a, Action::Scroll { .. }))
                        .then(|| self.under(tree, p).filter(around))
                        .flatten();
                    l.element = Some(whole.unwrap_or(e));
                }
            }
        }
        // Scrolling presses nothing, so it does not matter what is there.
        if l.element.is_none()
            && !matches!(a, Action::Scroll { .. })
            && let Some(p) = l.points.last()
        {
            l.element = self.under(tree, *p);
        }
        Ok(l)
    }

    /// The control at `p`, asked live; from the snapshot when the app does not answer.
    pub fn under<T: UiTree>(&self, tree: &mut T, p: Point) -> Option<UiElement> {
        match tree.element_at(p) {
            Ok(Some(e)) => Some(e),
            _ if !self.stale => self.snap.hit(p).cloned(),
            _ => None,
        }
    }

    /// What has the keyboard, asked live; from the snapshot when the app does not answer. An
    /// app takes a moment to tell where a Tab went, and until it does, nobody knows.
    pub fn focused<T: UiTree>(&self, tree: &mut T) -> Option<UiElement> {
        let mut live = tree.focused();
        if let Some(from) = &self.tabbed_from {
            let here = |e: &UiElement| {
                e.role == from.role && e.name == from.name && e.bounds == from.bounds
            };
            let t = Instant::now();
            while matches!(&live, Ok(Some(e)) if here(e)) {
                if t.elapsed() > TAB_TAKES {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(10));
                live = tree.focused();
            }
        }
        match live {
            Ok(Some(e)) => Some(e),
            _ if !self.stale => self.snap.focused().cloned(),
            _ => None,
        }
    }

    /// Everything the safety rules look at around `a`, which goes to the window at `place`.
    pub fn context<T: UiTree>(
        &self,
        tree: &mut T,
        a: &Action,
        place: &Place,
        landing: &Landing,
        (waypoint, policy): (&str, &Policy),
        budget: Duration,
    ) -> Context {
        let element = landing.element.as_ref();
        let mut ctx = Context::new(place.app.clone(), place.title.clone());
        ctx.console = place.console;
        ctx.intent = waypoint.to_string();
        let browser = BROWSERS.contains(&ctx.app.as_str());
        let boxes = ctx.takes_commands();
        // A row in an editor may be a command in the list under its box.
        let row =
            EDITORS.contains(&ctx.app.as_str()) && element.is_some_and(|e| e.role == "listitem");
        let asks = needs_focus(a) || ((boxes || row) && !matches!(a, Action::Scroll { .. }));
        ctx.again = boxes && element.is_some() && tree.opens_on_click();
        let focused = asks.then(|| self.focused(tree)).flatten();
        if place.behind {
            // Nothing is known of that window but what is under the pointer.
            ctx.page = place.page.clone();
            ctx.element = element.map(|e| judged(e, true));
            ctx.dragged = landing.from.as_ref().map(|e| judged(e, true));
            return ctx;
        }

        // The words around a plain "Yes", the page's address, what the Run box holds and what
        // kind of file a row is must be the current ones: a dialog may have opened, or a page
        // loaded, since the snapshot.
        let pressed = element.or(focused.as_ref());
        let by_letter = element.is_none() && is_letter(a);
        let answers = |e: &UiElement| {
            is_plain_answer(&e.name) || (by_letter && matches!(e.role.as_str(), "button" | "link"))
        };
        let plain = pressed.is_some_and(answers);
        // "Open" above a list is about the row that has the keyboard.
        let about = pressed
            .filter(|e| plain || row_of(&self.snap, e).is_some())
            .or(focused.as_ref());
        let listed = boxes && about.is_some_and(|e| row_of(&self.snap, e).is_some());
        let moved_on = ctx.title != self.snap.title;
        let again = moved_on && (browser || (boxes && pressed.is_some()));
        let fresh = (again || (self.is_old() && (plain || listed)))
            .then(|| tree.snapshot(budget.min(RERUN_TREE_BUDGET)).ok())
            .flatten();
        let snap = fresh.as_ref().unwrap_or(&self.snap);

        if let Some(row) = about.filter(|_| listed).and_then(|e| row_of(snap, e)) {
            ctx.around = cells(snap, row);
        } else if plain && let Some(e) = pressed {
            ctx.around = snap.around(e.center());
        }
        if boxes {
            ctx.shows = shown_in_box(snap, focused.as_ref());
        }
        ctx.password_near = snap.elements.iter().any(is_secret);
        if browser {
            // The page that is acted on, but a private one beside it comes first.
            let urls = snap.page_urls();
            let hidden = urls.into_iter().find(|u| policy.hides_page(u));
            let there = pressed.and_then(|e| snap.page_url_at(e.center()));
            let page = hidden.or(there).or_else(|| snap.page_url());
            ctx.page = page.map(str::to_string);
            ctx.page_unknown =
                ctx.page.is_none() && (page_unread(snap) || (moved_on && fresh.is_none()));
        }
        let in_page = |e: &UiElement| !browser || snap.in_page(e);
        ctx.element = element.map(|e| judged(e, in_page(e)));
        ctx.dragged = landing.from.as_ref().map(|e| judged(e, in_page(e)));
        ctx.focused = focused.as_ref().map(|e| judged(e, in_page(e)));
        ctx
    }
}

/// Whether a browser's window shows a page, and `snap` does not say which.
pub(super) fn page_unread(snap: &UiSnapshot) -> bool {
    let shows_one = |e: &UiElement| e.role == "document";
    (snap.elements.is_empty() || snap.elements.iter().any(shows_one)) && snap.page_url().is_none()
}

/// A control as the safety rules see it.
fn judged(e: &UiElement, in_page: bool) -> Element {
    Element {
        role: e.role.clone(),
        name: e.name.clone(),
        value: e.value.clone(),
        is_password: e.is_password,
        in_page,
    }
}

/// Whether a click on `e` goes to a control of its own, not to a page that holds others.
pub(super) fn presses(e: &UiElement) -> bool {
    e.actionable() && e.role != "document"
}

/// Whether a password or a code goes into `e`.
pub(super) fn is_secret(e: &UiElement) -> bool {
    judged(e, true).is_secret()
}

fn is_box(e: &UiElement) -> bool {
    matches!(e.role.as_str(), "edit" | "combobox")
}

/// What the box of a window that takes commands holds: the one with the keyboard, or the first
/// one when a button has it.
fn shown_in_box(snap: &UiSnapshot, focused: Option<&UiElement>) -> Option<String> {
    let first = || snap.elements.iter().find(|e| is_box(e) && has_value(e));
    let at = focused.filter(|e| is_box(e)).or_else(first)?;
    at.value.clone().filter(|v| !v.trim().is_empty())
}

fn has_value(e: &UiElement) -> bool {
    e.value.as_deref().is_some_and(|v| !v.trim().is_empty())
}

/// The row of a list that `e` is, or is a cell of.
fn row_of<'a>(snap: &'a UiSnapshot, e: &'a UiElement) -> Option<&'a UiElement> {
    let is_row = |e: &UiElement| matches!(e.role.as_str(), "listitem" | "dataitem");
    if is_row(e) {
        return Some(e);
    }
    if !matches!(e.role.as_str(), "edit" | "text") {
        return None;
    }
    let around = |r: &&UiElement| is_row(r) && r.bounds.contains(e.center());
    let rows = snap.elements.iter().filter(around);
    rows.min_by_key(|r| r.bounds.area())
}

/// The other cells of a file's row: its type, its size, its date. Not its name, whose words say
/// nothing about what it is.
fn cells(snap: &UiSnapshot, row: &UiElement) -> String {
    let mut out = String::new();
    for e in &snap.elements {
        let text = e.value.as_deref().filter(|v| !v.is_empty());
        let text = text.unwrap_or(&e.name).trim();
        if e.bounds.area() < row.bounds.area()
            && row.bounds.contains(e.center())
            && !text.is_empty()
            && text != row.name
        {
            out.push_str(text);
            out.push('\n');
        }
    }
    out
}

/// The window an action goes to: the one in front, or the one that is under its point.
#[derive(Debug, Clone, Default)]
pub(super) struct Place {
    pub app: String,
    pub title: String,
    /// A console window, whatever program runs in it.
    pub console: bool,
    /// Another window than the one in front, so the snapshot says nothing about it.
    pub behind: bool,
    /// The address of the page in it, when it is a browser's window behind the front one.
    pub page: Option<String>,
    /// The platform's number for the window under the point, when it could tell.
    pub handle: Option<isize>,
}

impl Place {
    /// The window in front, where the keyboard is.
    pub fn front(front: Option<&Foreground>) -> Self {
        front.map_or_else(Self::default, |f| Self {
            app: f.app.to_lowercase(),
            title: f.title.clone(),
            console: f.console,
            ..Self::default()
        })
    }
}

/// A key or a text that a dialog's button may take for its own letter: "Y" for "Yes".
fn is_letter(a: &Action) -> bool {
    match a {
        Action::Type { target, .. } => target.is_none(),
        Action::Key(c) => matches!(c.key, Key::Char(_)) && !c.has(Modifier::Ctrl),
        _ => false,
    }
}

/// Whether the rules for `a` depend on what has the keyboard. Asking takes a moment, so moving
/// the caret or pressing Ctrl+C does not.
pub(super) fn needs_focus(a: &Action) -> bool {
    match a {
        Action::Type { target, .. } => target.is_none(),
        Action::Key(c) => match c.key {
            Key::Enter | Key::Space | Key::Delete => true,
            Key::Insert => c.has(Modifier::Shift),
            // Pasting, and what a terminal takes for Enter.
            Key::Char('v' | 'm' | 'j') if c.has(Modifier::Ctrl) => true,
            Key::Char(_) => !c.has(Modifier::Ctrl) && !c.has(Modifier::Win),
            _ => false,
        },
        _ => false,
    }
}
