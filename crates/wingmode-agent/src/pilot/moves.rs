//! What an action comes down to: the pointer, the keys, the accessibility API, and the reading
//! back afterwards. Nothing here decides whether an action may run.

use std::time::{Duration, Instant};

use wingmode_core::{
    Action, Chord, Error, Foreground, Injector, Key, Modifier, Motion, MouseButton, Point, Result,
    ScrollDir, UiElement, UiTree,
};
use wingmode_safety::{Context, Permit, classify};

use super::cockpit::{Cockpit, Flow, REST_DROPPED};
use super::seen::{Landing, RERUN_TREE_BUDGET, Seen, is_secret, presses, target_of};
use super::{Operator, STOP_POLL};

/// Brief pause after clicking an input field in real flights so slow apps accept focus before
/// Ctrl+A.
const TYPE_FOCUS_SETTLE: Duration = Duration::from_millis(45);
/// Text this long goes in through the clipboard, at once, rather than letter by letter.
const PASTE_MIN_CHARS: usize = 160;
/// ... and text of several lines from this length: an editor's auto-indent and a chat's Enter
/// would spoil it typed.
const PASTE_MIN_CHARS_LINES: usize = 40;
/// Longest wait for an app's window after `open`.
const OPEN_WAIT: Duration = Duration::from_secs(6);
/// ... and when that app is in front already.
const OPEN_AGAIN_WAIT: Duration = Duration::from_millis(1200);

impl<T: UiTree, I: Injector, O: Operator> Cockpit<'_, T, I, O> {
    /// Prefers the accessibility API (press, tick, set the value) over the mouse when the
    /// action names an element. `None` when the app does not support it.
    pub(super) fn act_natively(
        &mut self,
        a: &Action,
        permit: &Permit,
        landing: &Landing,
        seen: &mut Seen,
    ) -> Option<Flow> {
        let el = target_of(a).and(landing.element.as_ref())?;
        let handled = match a {
            Action::Click {
                button: MouseButton::Left,
                count: 1,
                ..
            } => match self.tree.try_invoke(el) {
                Ok(done) => done,
                Err(e) => {
                    // The press may have landed: a fallback click could press twice.
                    self.ran(a, permit, format!("{a}  # {e}"), seen);
                    self.history.push(REST_DROPPED.into());
                    return Some(Flow::Look);
                }
            },
            Action::Type { text, .. } if !text.contains(['\n', '\r']) => {
                self.tree.try_set_value(el, text).unwrap_or(false)
            }
            _ => false,
        };
        if handled {
            let note = format!("{a}  # {} \"{}\" (native)", el.role, el.name);
            self.ran(a, permit, note, seen);
            return Some(Flow::Next);
        }
        // Ask for direct keyboard focus before falling back to click + Ctrl+A, so a slow app
        // does not select the whole page.
        if matches!(a, Action::Type { .. }) {
            let _ = self.tree.try_focus(el);
        }
        None
    }

    /// After a hold: waits for the window the person approved for to be in front again (the
    /// review card may have taken the keyboard), then checks that the same thing is still
    /// under the action. Updates where it lands.
    pub(super) fn still_there(
        &mut self,
        a: &Action,
        before: Option<&Foreground>,
        had_focus: Option<&UiElement>,
        landing: &mut Landing,
        seen: &Seen,
        page: Option<&str>,
    ) -> std::result::Result<(), String> {
        if let Some(before) = before {
            for attempt in 0..8 {
                let now = self.input.foreground();
                if let Some(n) = &now
                    && n.app == before.app
                    && n.handle == before.handle
                {
                    self.shows_the_same(before, n, page)?;
                    break;
                }
                if attempt == 7 {
                    return Err(format!(
                        "{} is no longer in front after the approval",
                        before.app
                    ));
                }
                if attempt == 2 && !before.title.is_empty() {
                    let _ = self.input.focus_window(&before.title);
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        }
        let same = |then: &UiElement, now: &UiElement| {
            then.role == now.role && then.name == now.name && then.is_password == now.is_password
        };
        if let (Some(id), Some(then)) = (target_of(a), landing.element.clone()) {
            // A tree that cannot be read right now changes nothing; one that can must agree.
            let Ok(fresh) = self.tree.snapshot(self.opts.tree_budget) else {
                return Ok(());
            };
            return match fresh.find_again(&then) {
                Some(now) if same(&then, now) => {
                    landing.points = vec![now.center()];
                    landing.element = Some(now.clone());
                    Ok(())
                }
                // The button around a label is asked live, and the tree may leave it out.
                None if landing
                    .points
                    .last()
                    .and_then(|p| seen.under(self.tree, *p))
                    .is_some_and(|now| same(&then, &now)) =>
                {
                    Ok(())
                }
                _ => Err(format!(
                    "e{id} {} \"{}\" changed while waiting for approval",
                    then.role, then.name
                )),
            };
        }
        if let (Some(then), Some(p)) = (&landing.element, landing.points.last()) {
            return match seen.under(self.tree, *p) {
                Some(now) if !same(then, &now) => Err(format!(
                    "{} \"{}\" is no longer there after the approval",
                    then.role, then.name
                )),
                _ => Ok(()),
            };
        }
        if let Some(then) = had_focus {
            return match seen.focused(self.tree) {
                Some(now) if !same(then, &now) => Err(format!(
                    "the keyboard moved from {} \"{}\" while waiting for approval",
                    then.role, then.name
                )),
                _ => Ok(()),
            };
        }
        Ok(())
    }

    /// Whether a window still shows the chat, the document or the page it did, by its title: a
    /// yes to "Send" was for that one.
    fn shows_the_same(
        &mut self,
        then: &Foreground,
        now: &Foreground,
        page: Option<&str>,
    ) -> std::result::Result<(), String> {
        if says(&then.title) == says(&now.title) {
            return Ok(());
        }
        let place = |url: &str| url.split(['?', '#']).next().map(str::to_string);
        if let Some(page) = page
            && let Ok(fresh) = self.tree.snapshot(self.opts.tree_budget)
            && fresh
                .page_urls()
                .into_iter()
                .any(|u| place(u) == place(page))
        {
            return Ok(());
        }
        Err("the window shows something else since the approval was asked for".into())
    }

    /// Reads a field back after typing into it by key presses. Returns what it shows when that
    /// is not what was typed.
    pub(super) fn typed_wrong(&mut self, a: &Action, field: Option<&UiElement>) -> Option<String> {
        let Action::Type { text, .. } = a else {
            return None;
        };
        target_of(a)?;
        let field = field.filter(|e| matches!(e.role.as_str(), "edit" | "combobox"))?;
        let want: String = bare(text).chars().take(200).collect();
        if is_secret(field) || want.is_empty() || text.contains('\n') {
            return None;
        }
        // Apps take a moment to show the last letters.
        let mut shows = None;
        for pause in [0, 60, 150, 250] {
            std::thread::sleep(Duration::from_millis(pause));
            let now = self.tree.focused().ok()??;
            if is_secret(&now) || now.role != field.role {
                return None;
            }
            let value = now.value?;
            if bare(&value).contains(&want) {
                return None;
            }
            shows = Some(value);
        }
        shows.map(|v| v.chars().take(160).collect())
    }

    /// Starts an app or opens an address, then waits for its window, so the next line of the
    /// same reply already lands in it.
    pub(super) fn open(
        &mut self,
        a: &Action,
        what: &str,
        permit: &Permit,
        before: Option<&Foreground>,
        seen: &mut Seen,
    ) -> Result<Flow> {
        let opened = match self.input.open(what) {
            Ok(Some(name)) => name,
            Ok(None) => {
                return self.skip(
                    a,
                    "no installed app has that name: try its exact name, focus a window that is \
                     already open, or its website",
                );
            }
            Err(e) => return self.skip(a, &e.to_string()),
        };
        // An app that is already in front stays there: nothing to wait for but its new window.
        let there = before.is_some_and(|b| b.title.to_lowercase().contains(&opened.to_lowercase()));
        let patience = if there { OPEN_AGAIN_WAIT } else { OPEN_WAIT };
        let t = Instant::now();
        let mut arrived = false;
        while t.elapsed() < patience {
            if self.op.stop_requested() {
                return self.stopped();
            }
            let now = self.input.foreground();
            if now.is_none() && before.is_none() {
                break;
            }
            // A window without a title yet is still being made.
            if now.as_ref() != before && now.is_some_and(|n| !n.title.trim().is_empty()) {
                arrived = true;
                break;
            }
            std::thread::sleep(STOP_POLL);
        }
        if arrived || there {
            self.ran(a, permit, format!("{a}  # opened \"{opened}\""), seen);
            Ok(Flow::Next)
        } else {
            let note =
                format!("{a}  # started \"{opened}\"; its window did not come to the front yet");
            self.ran(a, permit, note, seen);
            Ok(Flow::Look)
        }
    }
}

/// What a permit was given for, to hold against what is under the pointer once it arrives: a
/// page may have moved, or a dialog come up, while the model was thinking or the mouse was on
/// its way.
pub(super) struct Aim<'a> {
    pub a: &'a Action,
    pub permit: &'a Permit,
    pub ctx: &'a Context,
    pub landing: &'a Landing,
    pub seen: &'a Seen,
    /// The window under the point before the mouse set off.
    pub window: Option<isize>,
}

impl Aim<'_> {
    /// `Err` when a press at `p` would do something else than what was allowed.
    pub fn check<T: UiTree>(&self, tree: &mut T, p: Point) -> Result<()> {
        let other = tree
            .window_at(p)
            .is_some_and(|w| !w.minor && self.window.is_some_and(|then| then != w.handle));
        if other {
            return Err(Error::Other(
                "another window came up there: look again".into(),
            ));
        }
        let Ok(Some(now)) = tree.element_at(p) else {
            return Ok(());
        };
        let then = self.landing.element.as_ref();
        if then.is_some_and(|t| t.role == now.role && t.name == now.name) {
            return Ok(());
        }
        let ctx = Context {
            element: Some(self.seen.judged(&now, &self.ctx.app)),
            ..self.ctx.clone()
        };
        let verdict = classify(self.a, &ctx);
        let more = verdict.refuse || verdict.class > self.permit.class();
        // A yes is for the control the person saw, not for its neighbour.
        let named = presses(&now) && !now.name.is_empty();
        let swapped = named && then.is_some_and(|t| !overlap(&t.name, &now.name));
        // An app may answer with the row a button is in.
        let holds =
            |t: &UiElement| now.bounds.contains(t.center()) && now.bounds.area() > t.bounds.area();
        let by_id = target_of(self.a).is_some();
        let around = by_id && then.is_some_and(holds);
        if more || (swapped && !around && self.permit.approved()) {
            return Err(Error::Other(format!(
                "{} \"{}\" came up under the pointer: look again",
                now.role, now.name
            )));
        }
        // Another control lies there. The one that was meant must at least still exist.
        if swapped
            && by_id
            && let Some(t) = then
            && let Ok(fresh) = tree.snapshot(RERUN_TREE_BUDGET)
            && fresh.find_again(t).is_none_or(|t| !t.bounds.contains(p))
        {
            return Err(Error::Stale(format!(
                "{} \"{}\" is not where it was: look again",
                t.role, t.name
            )));
        }
        Ok(())
    }
}

fn overlap(a: &str, b: &str) -> bool {
    a.contains(b) || b.contains(a)
}

/// Runs one action. The permit must have been issued for exactly this action. `arrived` has the
/// last word once the pointer is where a click goes.
pub(super) fn execute<I: Injector>(
    input: &mut I,
    permit: &Permit,
    a: &Action,
    landing: &Landing,
    glide: Motion,
    paste: bool,
    mut arrived: impl FnMut(Point) -> Result<()>,
) -> Result<Option<String>> {
    if !permit.covers(a) {
        return Err(Error::Input(format!("no permit for `{a}`")));
    }
    let at = |i: usize| {
        landing
            .points
            .get(i)
            .copied()
            .ok_or_else(|| Error::Other(format!("`{a}` has no resolved target")))
    };
    match a {
        Action::Click { button, count, .. } => {
            input.pointer_move(at(0)?, glide)?;
            arrived(at(0)?)?;
            input.click(*button, *count)?;
        }
        Action::Type { target, text } => {
            if target.is_some() {
                input.pointer_move(at(0)?, glide)?;
                arrived(at(0)?)?;
                input.click(MouseButton::Left, 1)?;
                if !matches!(glide, Motion::Instant) {
                    std::thread::sleep(TYPE_FOCUS_SETTLE);
                }
                // Typing into a field means filling it, not appending to whatever a search
                // box still holds; into a document, it means writing at its end, not where
                // the click happened to land.
                let named = target_of(a).and(landing.element.as_ref());
                match named.map(|e| e.role.as_str()) {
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
            put_in(input, text, paste)?;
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
            input.button(MouseButton::Left, true)?;
            let r = input.pointer_move(at(1)?, Motion::Glide { ms: 200 });
            input.button(MouseButton::Left, false)?;
            r?;
        }
        Action::Focus(name) => {
            // What follows in the reply is meant for that window, not for the one in front now.
            let Some(title) = input.focus_window(name)? else {
                return Err(Error::Other(
                    "no window has that title: use one from the list, or open the app".into(),
                ));
            };
            return Ok(Some(format!("{a}  # focused \"{title}\"")));
        }
        _ => {}
    }
    Ok(None)
}

/// Types `text`, or pastes it when it is long. The line breaks at its end are pressed as
/// Enter either way, since that is what they are for.
fn put_in<I: Injector>(input: &mut I, text: &str, paste: bool) -> Result<()> {
    let body = text.trim_end_matches('\n');
    let chars = body.chars().count();
    let long = chars >= PASTE_MIN_CHARS || (body.contains('\n') && chars >= PASTE_MIN_CHARS_LINES);
    if paste && long && input.paste_text(body)? {
        for _ in 0..text.len() - body.len() {
            input.key(&Chord::new(vec![], Key::Enter))?;
        }
        return Ok(());
    }
    if !text.is_empty() {
        input.type_text(text)?;
    }
    Ok(())
}

/// What a title says besides counting unread messages and marking what is not saved:
/// `general - Acme - 1 new item - Slack`, `(3) Inbox`, `● main.rs`.
fn says(title: &str) -> String {
    let parts = title.split(['|', '•', '·']).flat_map(|p| p.split(" - "));
    // "1 new item", but not "2026 budget.xlsx".
    let counts = |p: &str| {
        let first = p.split_whitespace().next().unwrap_or_default();
        (1..=3).contains(&first.len()) && first.chars().all(|c| c.is_ascii_digit())
    };
    let named = parts.enumerate().filter(|(i, p)| *i == 0 || !counts(p));
    let letters = |p: &str| p.chars().filter(|c| c.is_alphabetic()).collect::<String>();
    named.map(|(_, p)| letters(p)).collect()
}

/// Letters and digits only, lowercase: what is left when a field formats what was typed.
fn bare(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}
