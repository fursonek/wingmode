//! Layer 1 of the classification: deterministic rules, no model.
//!
//! The rules look at the action, the app in front, the web page in it, the element the action
//! lands on (by id or by asking what is under the point) and the element that has the
//! keyboard. Where the tree is blind, the current waypoint ("Sending the invoice") stands in.

use wingmode_core::{Action, Key, Modifier, MouseButton, RiskClass, Target};

use crate::commands::{self, Then, Written};
use crate::context::{Context, Element, Kind};
use crate::keys::{chord, enter_here, typed_at_button};
use crate::lists::*;
use crate::press::{click_on, press, press_blind, quoted};
use crate::words::{denied_word, names, norm};

/// The rules' verdict on one action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assessment {
    pub class: RiskClass,
    /// Why, in a few words, for the review card and the flight log.
    pub why: String,
    /// Wingmode will not do this at all (a denied app).
    pub refuse: bool,
    /// What is typed is a password or a code, whatever class the action has: it is neither
    /// shown nor written down.
    pub secret: bool,
    /// The command this would run, with a NUL for each part nobody saw typed.
    pub command: Option<String>,
}

impl Assessment {
    pub(crate) fn safe() -> Self {
        Self {
            class: RiskClass::Safe,
            why: String::new(),
            refuse: false,
            secret: false,
            command: None,
        }
    }

    pub(crate) fn of(class: RiskClass, why: impl Into<String>) -> Self {
        Self {
            class,
            why: why.into(),
            ..Self::safe()
        }
    }

    pub(crate) fn command(line: &str, why: impl Into<String>) -> Self {
        Self {
            command: Some(line.to_string()),
            ..Self::of(RiskClass::Run, why)
        }
    }

    fn secret(why: impl Into<String>) -> Self {
        Self {
            secret: true,
            ..Self::of(RiskClass::Secret, why)
        }
    }

    /// As a secret: what was meant for a place Wingmode keeps out of is not written down.
    fn refused(why: impl Into<String>) -> Self {
        Self {
            refuse: true,
            ..Self::secret(why)
        }
    }

    pub(crate) fn is_safe(&self) -> bool {
        self.class == RiskClass::Safe
    }

    pub(crate) fn max(self, other: Self) -> Self {
        let secret = self.secret || other.secret;
        let top = if other.refuse || (!self.refuse && other.class > self.class) {
            other
        } else {
            self
        };
        Self { secret, ..top }
    }
}

/// Whether this app or window title is on the built-in deny list. Its window is kept out of
/// screenshots and its title out of the window list.
pub fn is_denied(app: &str, title: &str) -> bool {
    DENY_APPS.contains(&app.to_lowercase().as_str()) || denied_word(title).is_some()
}

/// Whether the web page at `url` is a password vault or a browser's own password page.
pub fn page_is_denied(url: &str) -> bool {
    Context {
        page: Some(url.to_string()),
        ..Context::default()
    }
    .denied_page()
    .is_some()
}

/// Longest address `open` follows without asking. Text read from the screen could be carried
/// out of the computer inside a longer one.
const MAX_PLAIN_URL: usize = 220;

/// Starting an app by its Start menu name, or opening a web address.
fn open(what: &str) -> Assessment {
    let w = norm(what);
    if let Some(d) = denied_word(&w) {
        return Assessment::refused(format!("Wingmode does not act in {d}"));
    }
    if w.starts_with("https://") || w.starts_with("http://") {
        if page_is_denied(&w) {
            return Assessment::refused("Wingmode does not open password pages");
        }
        return if w.chars().count() > MAX_PLAIN_URL {
            Assessment::of(
                RiskClass::Send,
                "this address carries a lot of text with it",
            )
        } else {
            Assessment::safe()
        };
    }
    // Only installed apps by name: no files, no other schemes, no arguments.
    if w.contains(['\\', '/', ':', '|', '"', '%']) {
        return Assessment::refused("open takes an app's name or an https address");
    }
    if RISKY_RUN_NAMES.contains(&w.trim_end_matches(".exe")) {
        return Assessment::of(RiskClass::Run, format!("\"{w}\" can run commands"));
    }
    if names(&w, DELETE_WORDS).is_some() {
        return Assessment::of(RiskClass::Delete, format!("\"{w}\" removes something"));
    }
    Assessment::safe()
}

// ---------- the verdict ----------

/// Classifies one action. Non-input actions are always safe.
pub fn classify(a: &Action, ctx: &Context) -> Assessment {
    // Moving on to another window is how the pilot leaves a denied one.
    if let Action::Focus(q) = a {
        return match denied_word(q) {
            Some(w) => Assessment::refused(format!("Wingmode does not act in {w}")),
            None => Assessment::safe(),
        };
    }
    if let Action::Open(what) = a {
        return open(what);
    }
    if ctx.app_in(OWN_APPS) {
        return Assessment::refused("Wingmode does not act in its own window");
    }
    if ctx.app_in(DENY_APPS) {
        return Assessment::refused(format!("Wingmode does not act in {}", ctx.app_name()));
    }
    if let Some(w) = denied_word(&ctx.title) {
        return Assessment::refused(format!("Wingmode does not act in {w}"));
    }
    if let Some(p) = ctx.denied_page() {
        // Going somewhere else through the address bar is fine; acting on the page is not.
        let own = |e: &Option<Element>| e.as_ref().is_some_and(|e| !e.in_page);
        let leaves = match a {
            Action::Key(c) => {
                own(&ctx.focused)
                    || matches!(c.key, Key::Char('l' | 't' | 'w') if c.has(Modifier::Ctrl))
            }
            Action::Type { target: None, .. } => own(&ctx.focused),
            _ => own(&ctx.element),
        };
        let r = leaves.then(|| judge(a, ctx));
        // A script typed into the address bar runs in the page.
        return r
            .filter(|r| r.command.is_none())
            .unwrap_or_else(|| Assessment::refused(format!("Wingmode does not act on {p}")));
    }
    judge(a, ctx)
}

/// What an action does in a window Wingmode may act in.
fn judge(a: &Action, ctx: &Context) -> Assessment {
    let element = ctx.element.as_ref();
    match a {
        Action::Key(c) => chord(c, ctx),
        Action::Type { target, text } => {
            let field = if target.is_some() {
                element
            } else {
                ctx.focused.as_ref()
            };
            // The text goes where a click puts the keyboard, or where it is: on a button it
            // presses, however little it writes.
            let mut r = match target {
                Some(t) => click_on(element, matches!(t, Target::Pixel(_)), ctx),
                None => typed_at_button(text, ctx),
            };
            if field.is_some_and(Element::is_secret) {
                r = r.max(Assessment::secret("this is a password or code field"));
            } else if text.contains('\t') && ctx.password_near {
                r = r.max(Assessment::secret(
                    "the Tab in this text may move into a password field",
                ));
            }
            if text.contains(['\n', '\r']) {
                let typed = text.trim_end_matches(['\n', '\r']);
                let w = Written {
                    line: Some(ctx.typed_here.as_deref().unwrap_or(typed)),
                    then: match target {
                        _ if typed.is_empty() => Then::AsItStands,
                        Some(Target::Element(_)) => Then::Instead,
                        _ => Then::Behind(typed),
                    },
                };
                r = r.max(enter_here(ctx, target.and(element), w));
            }
            r
        }
        Action::Click { button, .. } if *button != MouseButton::Left && ctx.app_in(TERMINALS) => {
            commands::paste_in_terminal()
        }
        // A right click opens a menu; choosing from it is its own click.
        Action::Click {
            button: MouseButton::Right,
            ..
        } => Assessment::safe(),
        Action::Click { target, count, .. } => match element {
            Some(e) => {
                let opens = *count > 1
                    && ctx.app_in(FILE_MANAGERS)
                    && e.kind() != Kind::Acts
                    && commands::is_program(e, ctx);
                if opens {
                    return Assessment::of(
                        RiskClass::Run,
                        format!("opening \"{}\" runs it", quoted(e)),
                    );
                }
                click_on(element, matches!(target, Target::Pixel(_)), ctx)
            }
            None => press_blind(ctx),
        },
        Action::Drag { from, to } => {
            let nowhere = hardly_moves(*from, *to);
            match element {
                Some(e) if let Some(w) = names(&e.name, BIN_WORDS) => {
                    Assessment::of(RiskClass::Delete, format!("this drops it into \"{w}\""))
                }
                _ if nowhere => click_on(element, true, ctx),
                Some(e) if ctx.app_in(FILE_MANAGERS) && commands::is_program(e, ctx) => {
                    Assessment::of(
                        RiskClass::Run,
                        format!("dropping something on \"{}\" runs it", quoted(e)),
                    )
                }
                Some(e) => press(e, ctx),
                None => Assessment::safe(),
            }
        }
        _ => Assessment::safe(),
    }
}

/// Whether a drag ends where it began, which is a click to what is there.
fn hardly_moves(from: Target, to: Target) -> bool {
    const SLACK: i32 = 12;
    match (from, to) {
        (Target::Pixel(a), Target::Pixel(b)) => {
            (a.x - b.x).abs() <= SLACK && (a.y - b.y).abs() <= SLACK
        }
        _ => from == to,
    }
}

#[cfg(test)]
#[path = "risk_tests.rs"]
mod tests;
