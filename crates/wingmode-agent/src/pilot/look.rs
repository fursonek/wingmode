//! One look: the controls and the windows, what must stay private, and the picture.

use std::time::{Duration, Instant};

use wingmode_core::{
    Frame, Injector, Rect, Result, ScreenSource, UiSnapshot, UiTree, WindowInfo, hidden_parts,
};
use wingmode_safety::lists::{BROWSERS, OWN_APPS};
use wingmode_vision::{EncodedImage, encode_for_model, mask_rects};

use super::cockpit::Cockpit;
use super::seen::{CLOSED_TITLE, is_secret, page_unread};
use super::{FlightEvent, Operator, sleep_or_stop};
use crate::trace::HIDDEN;

/// How sharp a screenshot is (small text on large screens). Kept within what the model takes
/// without resizing it (about 1.15 MP at 16:9), so `@x,y` lands where the model meant.
pub(super) const LOOK_LONG_EDGE: u32 = 1456;
/// The first look covers every monitor side by side.
const OVERVIEW_LONG_EDGE: u32 = 1568;
/// How long a step waits for the screen to be capturable again: Windows shows its own secure
/// screen for a permission prompt, Ctrl+Alt+Del or the lock.
const CAPTURE_PATIENCE: Duration = Duration::from_secs(20);
/// A browser that did not answer in time gets this many times longer: the rules need the
/// address of the page.
const PAGE_PATIENCE: u32 = 3;
/// All there is, for a private window whose place is not known.
const EVERYWHERE: Rect = Rect::new(-100_000, -100_000, 200_000, 200_000);

const PRIVATE: &str = "The window in front is private: you cannot see it or act in it. Bring \
                       another window forward with focus or open, or say what you need and finish.";
const OWN: &str = "Wingmode's own window is in front, and you cannot see it or act in it. Bring \
                   another window forward with focus or open.";

/// What a step is about to show the model.
#[derive(Default)]
pub(super) struct View {
    pub snap: UiSnapshot,
    pub windows: Vec<WindowInfo>,
    /// Why the window in front is closed to the model, when it is: a private one, whose tree
    /// is left out and whose picture is black, or Wingmode's own.
    pub closed: Option<&'static str>,
    /// Desktop rectangles to black out.
    pub masks: Vec<Rect>,
}

/// The controls of the window in front. The rules go by them, so they are read whatever the
/// model is shown. When the app does not answer, which app it is still counts.
fn read_front<T: UiTree, I: Injector, O: Operator>(
    c: &mut Cockpit<'_, T, I, O>,
    windows: &[WindowInfo],
) -> UiSnapshot {
    let budget = c.opts.tree_budget;
    let front = windows.iter().find(|w| w.front);
    let mut read = c.tree.snapshot(budget);
    if read.is_err() && front.is_some_and(|w| BROWSERS.contains(&w.app.as_str())) {
        read = c.tree.snapshot(budget * PAGE_PATIENCE);
    }
    read.unwrap_or_else(|e| {
        tracing::warn!("accessibility snapshot failed, using pixels: {e}");
        let named = c.input.foreground().map(|f| (f.app, f.title));
        let (app, title) = named
            .or_else(|| front.map(|w| (w.app.clone(), w.title.clone())))
            .unwrap_or_default();
        UiSnapshot {
            app,
            title,
            window: front.map(|w| w.bounds).unwrap_or_default(),
            ..UiSnapshot::default()
        }
    })
}

/// Reads the window in front and the list of open windows, and works out what must stay
/// private: password and code fields, denied apps and pages, and the person's own list.
pub(super) fn look<T: UiTree, I: Injector, O: Operator>(c: &mut Cockpit<'_, T, I, O>) -> View {
    let mut windows = c.windows();
    let mut snap = read_front(c, &windows);
    let policy = &c.opts.policy;
    let private_app = !snap.app.is_empty() && policy.hides(&snap.app, &snap.title);
    // Two pages side by side are one window: a private one closes it.
    let private_page = match snap.page_urls() {
        urls if !urls.is_empty() => urls.iter().any(|url| policy.hides_page(url)),
        _ => policy.lists_sites() && BROWSERS.contains(&snap.app.as_str()) && page_unread(&snap),
    };
    let own = |app: &str| OWN_APPS.contains(&app);
    let own_front = own(&snap.app)
        || (snap.app.is_empty() && c.input.foreground().is_some_and(|f| own(&f.app)));
    let closed = if private_app || private_page {
        Some(PRIVATE)
    } else {
        own_front.then_some(OWN)
    };
    if closed == Some(PRIVATE) {
        for w in windows.iter_mut().filter(|w| w.front) {
            w.private = true;
        }
    }
    // A page nobody can name is blacked out while the person has sites on their list, and its
    // title stays out of the list. It can still be brought forward, and read then.
    let mut dark = windows.clone();
    for (w, d) in windows.iter_mut().zip(&mut dark) {
        if !w.private && c.page_unknown(w) {
            w.title = "(a page Wingmode could not read yet)".into();
            d.private = true;
        }
    }
    let mut masks = hidden_parts(&dark);
    if let Some(why) = closed {
        if why == PRIVATE {
            masks.push(if snap.window.area() > 0 {
                snap.window
            } else {
                EVERYWHERE
            });
        }
        snap.elements.clear();
        snap.title = CLOSED_TITLE.into();
        c.history.push(format!("({why})"));
    } else {
        for e in snap.elements.iter_mut().filter(|e| is_secret(e)) {
            masks.push(e.bounds);
            if let Some(v) = e.value.as_mut().filter(|v| !v.trim().is_empty()) {
                *v = HIDDEN.into();
            }
        }
    }
    View {
        snap,
        windows,
        closed,
        masks,
    }
}

/// The screenshot for this step, masked, and whether it shows every monitor. `Ok(None)` when
/// the person stopped the flight while waiting for the screen.
pub(super) async fn picture<S: ScreenSource, T: UiTree, I: Injector, O: Operator>(
    c: &mut Cockpit<'_, T, I, O>,
    screen: &mut S,
    view: &View,
    first: bool,
    long_edge: u32,
) -> Result<Option<(EncodedImage, bool)>> {
    // Step 1 with several monitors: all of them, small, so the model knows what is where;
    // then the monitor of the window in front, sharp.
    let overview = if first {
        screen.overview().unwrap_or_else(|e| {
            tracing::warn!("overview of all monitors failed: {e}");
            None
        })
    } else {
        None
    };
    let all_monitors = overview.is_some();
    let frame: Frame = match overview {
        Some(f) => f,
        None => {
            let t = Instant::now();
            let mut told = false;
            loop {
                match screen.latest() {
                    Ok(f) => break f,
                    Err(e) if t.elapsed() >= CAPTURE_PATIENCE => return Err(e),
                    Err(e) => {
                        tracing::warn!("screen not readable yet: {e}");
                        if !told && t.elapsed() > Duration::from_secs(1) {
                            told = true;
                            c.op.event(FlightEvent::Say(
                                "Windows is showing a screen I cannot see. Answer it, and I will go on.",
                            ));
                        }
                        if sleep_or_stop(c.op, Duration::from_millis(250)).await {
                            return Ok(None);
                        }
                    }
                }
            }
        }
    };
    let safe = mask_rects(&frame, &view.masks);
    let edge = if all_monitors {
        OVERVIEW_LONG_EDGE
    } else {
        long_edge
    };
    let img = encode_for_model(safe.as_ref(), edge, c.opts.jpeg_quality)?;
    Ok(Some((img, all_monitors)))
}
