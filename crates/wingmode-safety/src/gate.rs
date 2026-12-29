//! The gate, the permit and the hold.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::{Duration, Instant};

use wingmode_core::{Action, Chord, Key, Modifier, MouseButton, RiskClass, Target};
use wingmode_input::PhysicalPress;

use crate::commands::UNSEEN;
use crate::context::{Context, Kind};
use crate::lists::{BROWSERS, EDITORS};
use crate::policy::Policy;
use crate::risk::{Assessment, classify};
use crate::selection::Selection;

fn key_of(a: &Action) -> u64 {
    let mut h = DefaultHasher::new();
    a.to_string().hash(&mut h);
    h.finish()
}

/// Leave to run one action. It has no public constructor: it comes from [`Gate::authorize`]
/// or [`Gate::approve`], and it covers only the action it was issued for.
#[derive(Debug)]
pub struct Permit {
    key: u64,
    class: RiskClass,
    approved: bool,
    secret: bool,
}

impl Permit {
    pub fn covers(&self, a: &Action) -> bool {
        self.key == key_of(a)
    }

    pub fn class(&self) -> RiskClass {
        self.class
    }

    /// Whether the person approved it at a hold.
    pub fn approved(&self) -> bool {
        self.approved
    }

    /// Whether the action types a password or a code, which is neither shown nor written down.
    pub fn secret(&self) -> bool {
        self.secret
    }
}

/// A hold: the question for the review card. Only [`Gate::approve`] turns it into a permit.
#[derive(Debug, Clone)]
pub struct ReviewRequest {
    pub class: RiskClass,
    /// One question, in the brand's form. It may be the model's own.
    pub question: String,
    /// What a yes lets happen, whatever the question says: `Clicks “Send”`. A model that read a
    /// hostile page may ask about one thing and do another.
    pub deed: String,
    /// Why the rules held, for the card's readout and the flight log.
    pub why: String,
    /// The action types a password or a code, which is neither shown nor written down.
    pub secret: bool,
    pub action: Action,
    /// Shown when the card went up; an approval must come later.
    pub shown: Instant,
    key: u64,
}

impl ReviewRequest {
    /// The question after the person used the mouse or the keyboard. A yes gives no permit: the
    /// flight looks at the screen again, and every action after that is judged as usual.
    pub fn go_on() -> Self {
        let action = Action::Look;
        Self {
            class: RiskClass::Safe,
            question: "You used the mouse or keyboard. Go on with the task?".into(),
            deed: "Continues from what is on screen now".into(),
            why: String::new(),
            secret: false,
            key: key_of(&action),
            action,
            shown: Instant::now(),
        }
    }

    /// Starts the clock again when the card is actually on screen.
    pub fn mark_shown(&mut self) {
        self.shown = Instant::now();
    }
}

/// The person's yes, made with their own hands after the card appeared.
#[derive(Debug)]
pub struct PhysicalApproval {
    _press: PhysicalPress,
}

impl PhysicalApproval {
    /// `None` unless `press` happened after `req`'s card was shown.
    pub fn from_press(press: PhysicalPress, req: &ReviewRequest) -> Option<Self> {
        (press.at() >= req.shown).then_some(Self { _press: press })
    }
}

#[derive(Debug)]
pub enum Decision {
    Go(Permit),
    Hold(ReviewRequest),
    /// Wingmode will not do this; the reason is for the flight log and the person.
    Refuse(String),
}

/// Classifies each action and issues permits. One per flight, or per visit of another program:
/// it remembers a `hold` line the planner declared, what was typed where, and which files are
/// selected.
#[derive(Debug, Default)]
pub struct Gate {
    declared: Option<(RiskClass, String)>,
    typed: Option<Typed>,
    selection: Selection,
    policy: Policy,
}

/// The line that is being typed, and into which window.
#[derive(Debug)]
struct Typed {
    title: String,
    text: String,
    at: Instant,
}

/// How long text counts for the next window too: Start and the Run dialog take a moment to come
/// up, and text sent on its way before that arrives in them.
const LATE: Duration = Duration::from_secs(3);
/// The longest line kept.
const MAX_LINE: usize = 4000;
/// The most of a command, or of a tool's arguments, that fits on the card.
const SHOWN: usize = 90;

/// Ctrl+L, Alt+D, or a new tab or window.
fn goes_to_address(c: &Chord) -> bool {
    match c.key {
        Key::Char('l' | 't' | 'n' | 'k' | 'e') => c.mods == [Modifier::Ctrl],
        Key::Char('d') => c.mods == [Modifier::Alt],
        _ => false,
    }
}

/// The start of `text`, and how much of it the card leaves out.
fn shown(text: &str) -> (String, String) {
    let all = text.chars().count();
    if all <= SHOWN {
        return (text.to_string(), String::new());
    }
    let some = text.chars().take(SHOWN).collect();
    (some, format!("… and {} more characters", all - SHOWN))
}

/// `Run "cmd /c dir"?`, with `…` for what nobody saw typed.
fn command_question(line: &str) -> String {
    let line = line.replace(UNSEEN, "…");
    let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.trim_matches(['…', ' ']).is_empty() {
        return "Run a command Wingmode did not see?".into();
    }
    match shown(&line) {
        (all, rest) if rest.is_empty() => format!("Run \"{all}\"?"),
        (some, rest) => format!("Run \"{some}\"{rest}?"),
    }
}

/// `Run files.write with {"path":"C:/a.txt"}?`
fn tool_question(a: &Action) -> String {
    let Action::Tool { name, args } = a else {
        return format!("Run `{a}`?");
    };
    if args == "{}" {
        return format!("Run {name}?");
    }
    let (some, rest) = shown(args);
    format!("Run {name} with {some}{rest}?")
}

fn question(class: RiskClass, ctx: &Context, a: &Action) -> String {
    let app = ctx.app_name();
    let pastes = match a {
        Action::Key(c) => matches!(c.key, Key::Char('v') | Key::Insert),
        Action::Click { button, .. } => *button != MouseButton::Left,
        _ => false,
    };
    match class {
        RiskClass::Send => format!("Send from {app}?"),
        RiskClass::Delete => format!("Delete for good in {app}?"),
        RiskClass::Pay => format!("Pay in {app}?"),
        RiskClass::Secret => format!("Type into a password field in {app}?"),
        RiskClass::Run if pastes => format!("Paste into {app}?"),
        RiskClass::Run => format!("Run this in {app}?"),
        RiskClass::Safe => format!("Go ahead in {app}?"),
    }
}

impl Gate {
    pub fn new() -> Self {
        Self::default()
    }

    /// A gate that also follows the person's own rules.
    pub fn with_policy(policy: Policy) -> Self {
        Self {
            policy,
            ..Self::default()
        }
    }

    /// Takes over rules the person changed.
    pub fn set_policy(&mut self, policy: Policy) {
        self.policy = policy;
    }

    /// The person had the controls: what stands where is no longer known.
    pub fn forget(&mut self) {
        self.declared = None;
        self.typed = None;
        self.selection = Selection::default();
    }

    /// The planner's `hold` line: the next input action holds with at least `class`.
    pub fn declare(&mut self, class: RiskClass, question: impl Into<String>) {
        self.declared = Some((class, question.into()));
    }

    /// The line that stands where `a` acts, as far as it was seen typed, with what `a` types.
    fn line(&self, a: &Action, ctx: &Context) -> Option<String> {
        let here = self.typed.as_ref().filter(|t| t.title == ctx.title);
        let Action::Type { target, text } = a else {
            let late = || self.typed.as_ref().filter(|t| t.at.elapsed() < LATE);
            return match (here, late()) {
                (Some(t), _) => Some(t.text.clone()),
                (None, Some(t)) => Some(format!("{UNSEEN}{}", t.text)),
                (None, None) => None,
            };
        };
        let field = ctx.element.as_ref().map(|e| e.role.as_str());
        let mut line = match (target, field) {
            (None, _) => here.map(|t| t.text.clone()).unwrap_or_default(),
            // Typing into a named field fills it anew.
            (Some(Target::Element(_)), Some("edit" | "combobox")) => String::new(),
            _ => UNSEEN.to_string(),
        };
        line.push_str(text.trim_end_matches(['\n', '\r']));
        if let Some((cut, _)) = line.char_indices().rev().nth(MAX_LINE) {
            line.replace_range(..cut, "");
            line.insert(0, UNSEEN);
        }
        Some(line)
    }

    /// Keeps up with what `a` does to the line that is being typed.
    fn follow(&mut self, a: &Action, ctx: &Context) {
        match a {
            Action::Type { text, .. } => {
                // A line break sent the line off.
                let rest = match text.rsplit_once(['\n', '\r']) {
                    Some((_, rest)) => rest.to_string(),
                    None => ctx.typed_here.clone().unwrap_or_default(),
                };
                self.typed = (!rest.is_empty()).then(|| Typed {
                    title: ctx.title.clone(),
                    text: rest,
                    at: Instant::now(),
                });
            }
            // The address bar comes up with its text selected: typing replaces it.
            Action::Key(c) if ctx.app_in(BROWSERS) && goes_to_address(c) => self.typed = None,
            // Select all, then type: what follows replaces everything. In a terminal, which an
            // editor has too, the keys only go to the start of the line.
            Action::Key(c)
                if c.key == Key::Char('a')
                    && c.mods == [Modifier::Ctrl]
                    && !ctx.is_terminal()
                    && !ctx.app_in(EDITORS) =>
            {
                self.typed = None;
            }
            Action::Key(c) if matches!(c.key, Key::Enter | Key::Esc) => {
                self.typed = None;
            }
            // ... as does Space on a button.
            Action::Key(c)
                if c.key == Key::Space
                    && ctx.focused.as_ref().is_some_and(|e| e.kind() == Kind::Acts) =>
            {
                self.typed = None;
            }
            // Any other key may move the caret or change the text: remember that it did, so
            // "power", End, "shell" is not taken for "shell".
            Action::Key(_) => {
                let mut text = ctx.typed_here.clone().unwrap_or_default();
                text.push(UNSEEN);
                self.typed = Some(Typed {
                    title: ctx.title.clone(),
                    text,
                    at: Instant::now(),
                });
            }
            Action::Click { .. } | Action::Focus(_) | Action::Open(_) => self.typed = None,
            _ => {}
        }
    }

    /// Decides one action. Non-input actions always go.
    pub fn authorize(&mut self, a: &Action, ctx: &Context) -> Decision {
        let key = key_of(a);
        if !a.is_input() {
            return Decision::Go(Permit {
                key,
                class: RiskClass::Safe,
                approved: false,
                secret: false,
            });
        }
        let mut ctx = ctx.clone();
        ctx.typed_here = self.line(a, &ctx);
        ctx.picked = self.selection.picked(&ctx);
        ctx.menu_open = self.selection.menu_open(&ctx);
        ctx.again |= self.selection.again(a, &ctx);
        let Assessment {
            class,
            why,
            refuse,
            secret,
            command,
        } = classify(a, &ctx);
        let barred = match a {
            Action::Focus(q) => self.policy.refuses_focus(q),
            Action::Open(q) => self.policy.refuses_open(q),
            _ => self.policy.refuses(&ctx),
        };
        let declared = self.declared.take();
        self.follow(a, &ctx);
        self.selection.follow(a, &ctx);
        if refuse {
            return Decision::Refuse(why);
        }
        if let Some(why) = barred {
            return Decision::Refuse(why);
        }
        if class == RiskClass::Safe && declared.is_none() && !self.policy.ask_always {
            return Decision::Go(Permit {
                key,
                class,
                approved: false,
                secret,
            });
        }
        // The model may ask in its own words, but not about a command, which is shown as it is,
        // nor about a password, which its words might give away.
        let clicks = matches!(a, Action::Click { .. });
        let own = command.is_some() || secret || (class == RiskClass::Run && !clicks);
        let why = match &declared {
            _ if !why.is_empty() => why,
            Some(_) => "Wingmode asked before this step".to_string(),
            None => "you asked to approve every step".to_string(),
        };
        let top = declared.as_ref().map_or(class, |(d, _)| class.max(*d));
        let question = match (declared, &command) {
            (Some((_, asked)), _) if !own => asked,
            (_, Some(line)) if !secret => command_question(line),
            _ => question(class, &ctx, a),
        };
        Decision::Hold(ReviewRequest {
            class: top,
            question,
            deed: a.deed(ctx.element.as_ref().map(|e| e.name.as_str()), secret),
            why,
            secret,
            action: a.clone(),
            shown: Instant::now(),
            key,
        })
    }

    /// Decides a call to a tool of another program. Wingmode cannot tell what it does, so it
    /// asks each time, unless the person said this tool may run on its own.
    pub fn authorize_tool(&mut self, a: &Action, trusted: bool) -> Decision {
        let key = key_of(a);
        let declared = self.declared.take();
        let class = if trusted {
            RiskClass::Safe
        } else {
            RiskClass::Run
        };
        let (class, why) = match declared {
            // The question is the call itself, never the model's words for it.
            Some((d, _)) => (d.max(class), "Wingmode asked before this step"),
            None if !trusted => (
                class,
                "a tool of another program, which can do anything that program can",
            ),
            None if self.policy.ask_always => (class, "you asked to approve every step"),
            None => {
                return Decision::Go(Permit {
                    key,
                    class,
                    approved: false,
                    secret: false,
                });
            }
        };
        Decision::Hold(ReviewRequest {
            class,
            question: tool_question(a),
            deed: a.deed(None, false),
            why: why.into(),
            secret: false,
            action: a.clone(),
            shown: Instant::now(),
            key,
        })
    }

    /// The person approved the hold with a real click or key press.
    pub fn approve(&mut self, req: ReviewRequest, _yes: PhysicalApproval) -> Permit {
        Permit {
            key: req.key,
            class: req.class,
            approved: true,
            secret: req.secret,
        }
    }
}

#[cfg(test)]
#[path = "gate_tests.rs"]
mod tests;
