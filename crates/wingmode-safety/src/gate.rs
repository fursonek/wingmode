//! The gate, the permit and the hold.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::Instant;

use wingmode_core::{Action, RiskClass};
use wingmode_input::PhysicalPress;

use crate::risk::{Assessment, Context, classify};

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
}

/// A hold: the question for the review card. Only [`Gate::approve`] turns it into a permit.
#[derive(Debug, Clone)]
pub struct ReviewRequest {
    pub class: RiskClass,
    /// One question, in the brand's form.
    pub question: String,
    /// Why the rules held, for the card's readout and the flight log.
    pub why: String,
    pub action: Action,
    /// Shown when the card went up; an approval must come later.
    pub shown: Instant,
    key: u64,
}

impl ReviewRequest {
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

/// Classifies each action and issues permits. One per flight: it remembers a `hold` line the
/// planner declared and what was typed into the Run dialog.
#[derive(Debug, Default)]
pub struct Gate {
    declared: Option<(RiskClass, String)>,
    /// (window title, text) of the last `type` action.
    typed: Option<(String, String)>,
}

fn question(class: RiskClass, ctx: &Context, a: &Action, typed: Option<&str>) -> String {
    let app = ctx.app_name();
    match class {
        RiskClass::Send => format!("Send from {app}?"),
        RiskClass::Delete => format!("Delete for good in {app}?"),
        RiskClass::Pay => format!("Pay in {app}?"),
        RiskClass::Secret => format!("Type into a password field in {app}?"),
        RiskClass::Run => match typed {
            Some(t) if !t.is_empty() => format!("Run \"{t}\"?"),
            _ => format!("Run this in {app}?"),
        },
        RiskClass::Safe => format!("Go ahead with `{a}`?"),
    }
}

impl Gate {
    pub fn new() -> Self {
        Self::default()
    }

    /// The planner's `hold` line: the next input action holds with at least `class`.
    pub fn declare(&mut self, class: RiskClass, question: impl Into<String>) {
        self.declared = Some((class, question.into()));
    }

    /// Decides one action. Non-input actions always go.
    pub fn authorize(&mut self, a: &Action, ctx: &Context) -> Decision {
        let key = key_of(a);
        if !a.is_input() {
            return Decision::Go(Permit {
                key,
                class: RiskClass::Safe,
                approved: false,
            });
        }
        let mut ctx = ctx.clone();
        let typed_here = self
            .typed
            .as_ref()
            .filter(|(title, _)| *title == ctx.title)
            .map(|(_, t)| t.clone());
        if ctx.typed_here.is_none() {
            ctx.typed_here = typed_here.clone();
        }
        let run_text = match a {
            Action::Type { text, .. } => {
                let chunk = text.trim_end_matches(['\n', '\r']);
                match &typed_here {
                    Some(prev) => Some(format!("{prev}{chunk}")),
                    None => Some(chunk.to_string()),
                }
            }
            _ => typed_here.clone(),
        };
        if let Action::Type { .. } = a
            && let Some(combined) = &run_text
        {
            ctx.typed_here = Some(combined.clone());
        }
        let Assessment { class, why, refuse } = classify(a, &ctx);
        let declared = self.declared.take();
        match a {
            Action::Type { text, .. } => {
                let chunk = text.trim_end_matches(['\n', '\r']);
                let next = match self.typed.take() {
                    Some((title, mut prev)) if title == ctx.title => {
                        prev.push_str(chunk);
                        if prev.chars().count() > 512 {
                            prev = prev
                                .chars()
                                .rev()
                                .take(512)
                                .collect::<String>()
                                .chars()
                                .rev()
                                .collect();
                        }
                        prev
                    }
                    _ => chunk.to_string(),
                };
                self.typed = Some((ctx.title.clone(), next));
            }
            Action::Key(_) | Action::Click { .. } | Action::Focus(_) => self.typed = None,
            _ => {}
        }
        if refuse {
            return Decision::Refuse(why);
        }
        let (class, question, why) = match declared {
            Some((d, q)) => {
                let why = if why.is_empty() {
                    "Wingmode asked before this step".to_string()
                } else {
                    why
                };
                (d.max(class), q, why)
            }
            None if class == RiskClass::Safe => {
                return Decision::Go(Permit {
                    key,
                    class,
                    approved: false,
                });
            }
            None => (class, question(class, &ctx, a, run_text.as_deref()), why),
        };
        Decision::Hold(ReviewRequest {
            class,
            question,
            why,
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
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wingmode_core::{Chord, Key, Modifier};

    fn enter() -> Action {
        Action::Key(Chord::new(vec![], Key::Enter))
    }

    #[test]
    fn safe_actions_go_and_permits_cover_one_action() {
        let mut g = Gate::new();
        let ctx = Context::new("notepad.exe", "Untitled - Notepad");
        let a = Action::Type {
            target: None,
            text: "hello".into(),
        };
        let Decision::Go(p) = g.authorize(&a, &ctx) else {
            panic!("typing in Notepad should go")
        };
        assert!(p.covers(&a));
        assert!(!p.covers(&enter()));
        assert!(!p.approved());
    }

    #[test]
    fn holds_need_a_physical_press_after_the_card() {
        let mut g = Gate::new();
        let ctx = Context::new("slack.exe", "general - Slack");
        let Decision::Hold(mut req) = g.authorize(&enter(), &ctx) else {
            panic!("Enter in Slack should hold")
        };
        assert_eq!(req.class, RiskClass::Send);
        assert_eq!(req.question, "Send from Slack?");
        let early = PhysicalPress::simulated();
        std::thread::sleep(std::time::Duration::from_millis(2));
        req.mark_shown();
        assert!(PhysicalApproval::from_press(early, &req).is_none());
        let ok = PhysicalApproval::from_press(PhysicalPress::simulated(), &req).unwrap();
        let a = req.action.clone();
        let p = g.approve(req, ok);
        assert!(p.covers(&a) && p.approved());
        assert_eq!(p.class(), RiskClass::Send);
    }

    #[test]
    fn a_declared_hold_raises_but_never_lowers() {
        let mut g = Gate::new();
        let ctx = Context::new("explorer.exe", "Downloads");
        g.declare(RiskClass::Send, "Delete 1 file for good?");
        let del = Action::Key(Chord::new(vec![Modifier::Shift], Key::Delete));
        let Decision::Hold(req) = g.authorize(&del, &ctx) else {
            panic!()
        };
        assert_eq!(req.class, RiskClass::Delete);
        assert_eq!(req.question, "Delete 1 file for good?");
        // The declaration covered that action only.
        let notepad = Context::new("notepad.exe", "x - Notepad");
        assert!(matches!(g.authorize(&enter(), &notepad), Decision::Go(_)));
        // A declared hold on a safe action still asks.
        g.declare(RiskClass::Safe, "Close without saving?");
        assert!(matches!(g.authorize(&enter(), &notepad), Decision::Hold(_)));
    }

    #[test]
    fn the_run_dialog_remembers_what_was_typed() {
        let mut g = Gate::new();
        let run = Context::new("explorer.exe", "Run");
        let typed = |t: &str| Action::Type {
            target: None,
            text: t.into(),
        };
        assert!(matches!(
            g.authorize(&typed("notepad"), &run),
            Decision::Go(_)
        ));
        assert!(matches!(g.authorize(&enter(), &run), Decision::Go(_)));
        assert!(matches!(g.authorize(&typed("cmd"), &run), Decision::Go(_)));
        let Decision::Hold(req) = g.authorize(&enter(), &run) else {
            panic!("Enter after typing cmd should hold")
        };
        assert_eq!(req.question, "Run \"cmd\"?");
        // Split typing must not bypass the Run dialog check.
        assert!(matches!(g.authorize(&typed("cm"), &run), Decision::Go(_)));
        assert!(matches!(g.authorize(&typed("d"), &run), Decision::Go(_)));
        let Decision::Hold(req) = g.authorize(&enter(), &run) else {
            panic!("Enter after split-typed cmd should hold")
        };
        assert_eq!(req.question, "Run \"cmd\"?");
    }

    #[test]
    fn denied_apps_are_refused() {
        let mut g = Gate::new();
        let ctx = Context::new("keepassxc.exe", "Passwords.kdbx - KeePassXC");
        assert!(matches!(g.authorize(&enter(), &ctx), Decision::Refuse(_)));
        assert!(matches!(
            g.authorize(&Action::Wait { ms: 5 }, &ctx),
            Decision::Go(_)
        ));
    }
}
