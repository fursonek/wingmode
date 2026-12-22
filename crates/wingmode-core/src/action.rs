//! Actions the pilot can take. The text form (`Display`) is the action line protocol;
//! the parser lives in `wingmode-models`.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::geometry::Point;

/// What an action points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Target {
    /// Physical pixels relative to the image or monitor the model was shown.
    Pixel(Point),
    /// An accessibility element id from the current snapshot (`e12`). Used from M2.
    Element(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MouseButton {
    #[default]
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScrollDir {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Modifier {
    Ctrl,
    Alt,
    Shift,
    Win,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Key {
    Enter,
    Tab,
    Esc,
    Backspace,
    Delete,
    Insert,
    Home,
    End,
    PageUp,
    PageDown,
    Up,
    Down,
    Left,
    Right,
    Space,
    /// The Windows key on its own (opens Start).
    Win,
    /// F1 to F24.
    F(u8),
    /// A printable ASCII character, stored lowercase for letters.
    Char(char),
}

/// A key with modifiers held, such as `ctrl+shift+s`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Chord {
    /// Sorted and without duplicates.
    pub mods: Vec<Modifier>,
    pub key: Key,
}

impl Chord {
    pub fn new(mut mods: Vec<Modifier>, key: Key) -> Self {
        mods.sort();
        mods.dedup();
        Self { mods, key }
    }

    pub fn has(&self, m: Modifier) -> bool {
        self.mods.contains(&m)
    }
}

/// Risk classes from the plan's safety section. The highest class wins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum RiskClass {
    Safe,
    Send,
    Run,
    Secret,
    Pay,
    Delete,
}

impl RiskClass {
    pub const fn as_str(&self) -> &'static str {
        match self {
            RiskClass::Safe => "safe",
            RiskClass::Send => "send",
            RiskClass::Run => "run",
            RiskClass::Secret => "secret",
            RiskClass::Pay => "pay",
            RiskClass::Delete => "delete",
        }
    }

    /// What the button that says yes to it reads.
    pub const fn verb(&self) -> &'static str {
        match self {
            RiskClass::Send => "Send",
            RiskClass::Delete => "Delete for good",
            RiskClass::Pay => "Pay",
            RiskClass::Run => "Run it",
            RiskClass::Secret => "Continue",
            RiskClass::Safe => "Go ahead",
        }
    }

    pub fn from_word(s: &str) -> Option<Self> {
        Some(match s {
            "safe" => RiskClass::Safe,
            "send" => RiskClass::Send,
            "run" => RiskClass::Run,
            "secret" => RiskClass::Secret,
            "pay" => RiskClass::Pay,
            "delete" => RiskClass::Delete,
            _ => return None,
        })
    }
}

/// One line of a plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    Click {
        target: Target,
        button: MouseButton,
        count: u8,
    },
    Type {
        target: Option<Target>,
        text: String,
    },
    Key(Chord),
    Scroll {
        target: Option<Target>,
        dir: ScrollDir,
        amount: u32,
    },
    Drag {
        from: Target,
        to: Target,
    },
    /// Bring a window forward by title or app name.
    Focus(String),
    /// Start an installed app by name, or open an `https://` address in the default browser.
    Open(String),
    Wait {
        ms: u32,
    },
    /// Start a waypoint; the text follows the brand's FlightLog tenses.
    Waypoint(String),
    /// Ask the person before the next step.
    Hold {
        class: RiskClass,
        question: String,
    },
    Say(String),
    /// Ask for a screenshot with the next view, when the tree does not show enough.
    Look,
    /// Remember something read on screen (a price, a name) for later steps.
    Note(String),
    /// The model's own list of sub-tasks, shown to it every step.
    Task(TaskOp),
    /// Call a tool of another program. `args` is a JSON object on one line.
    Tool {
        name: String,
        args: String,
    },
    Done,
}

/// A change to the model's sub-task list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TaskOp {
    Add(String),
    /// Mark sub-task N (from 1) done.
    Done(u32),
}

impl Action {
    /// True for actions that touch the mouse or keyboard.
    pub fn is_input(&self) -> bool {
        matches!(
            self,
            Action::Click { .. }
                | Action::Type { .. }
                | Action::Key(_)
                | Action::Scroll { .. }
                | Action::Drag { .. }
                | Action::Focus(_)
                | Action::Open(_)
        )
    }
}

// ---------- text form ----------

fn write_quoted(f: &mut fmt::Formatter<'_>, s: &str) -> fmt::Result {
    f.write_str("\"")?;
    for c in s.chars() {
        match c {
            '"' => f.write_str("\\\"")?,
            '\\' => f.write_str("\\\\")?,
            '\n' => f.write_str("\\n")?,
            '\t' => f.write_str("\\t")?,
            c => write!(f, "{c}")?,
        }
    }
    f.write_str("\"")
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Target::Pixel(p) => write!(f, "@{},{}", p.x, p.y),
            Target::Element(id) => write!(f, "e{id}"),
        }
    }
}

impl fmt::Display for Modifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Modifier::Ctrl => "ctrl",
            Modifier::Alt => "alt",
            Modifier::Shift => "shift",
            Modifier::Win => "win",
        })
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Key::Enter => f.write_str("enter"),
            Key::Tab => f.write_str("tab"),
            Key::Esc => f.write_str("esc"),
            Key::Backspace => f.write_str("backspace"),
            Key::Delete => f.write_str("delete"),
            Key::Insert => f.write_str("insert"),
            Key::Home => f.write_str("home"),
            Key::End => f.write_str("end"),
            Key::PageUp => f.write_str("pageup"),
            Key::PageDown => f.write_str("pagedown"),
            Key::Up => f.write_str("up"),
            Key::Down => f.write_str("down"),
            Key::Left => f.write_str("left"),
            Key::Right => f.write_str("right"),
            Key::Space => f.write_str("space"),
            Key::Win => f.write_str("win"),
            Key::F(n) => write!(f, "f{n}"),
            Key::Char(c) => write!(f, "{c}"),
        }
    }
}

impl fmt::Display for Chord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for m in &self.mods {
            write!(f, "{m}+")?;
        }
        write!(f, "{}", self.key)
    }
}

impl fmt::Display for ScrollDir {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ScrollDir::Up => "up",
            ScrollDir::Down => "down",
            ScrollDir::Left => "left",
            ScrollDir::Right => "right",
        })
    }
}

impl fmt::Display for Action {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Action::Click {
                target,
                button,
                count,
            } => {
                write!(f, "click {target}")?;
                match button {
                    MouseButton::Left => {}
                    MouseButton::Right => f.write_str(" right")?,
                    MouseButton::Middle => f.write_str(" middle")?,
                }
                if *count == 2 {
                    f.write_str(" double")?;
                }
                Ok(())
            }
            Action::Type { target, text } => {
                f.write_str("type ")?;
                if let Some(t) = target {
                    write!(f, "{t} ")?;
                }
                write_quoted(f, text)
            }
            Action::Key(chord) => write!(f, "key {chord}"),
            Action::Scroll {
                target,
                dir,
                amount,
            } => {
                f.write_str("scroll ")?;
                if let Some(t) = target {
                    write!(f, "{t} ")?;
                }
                write!(f, "{dir} {amount}")
            }
            Action::Drag { from, to } => write!(f, "drag {from} {to}"),
            Action::Focus(name) => {
                f.write_str("focus ")?;
                write_quoted(f, name)
            }
            Action::Open(what) => {
                f.write_str("open ")?;
                write_quoted(f, what)
            }
            Action::Wait { ms } => write!(f, "wait {ms}ms"),
            Action::Waypoint(text) => {
                f.write_str("wp ")?;
                write_quoted(f, text)
            }
            Action::Hold { class, question } => {
                write!(f, "hold {} ", class.as_str())?;
                write_quoted(f, question)
            }
            Action::Say(text) => {
                f.write_str("say ")?;
                write_quoted(f, text)
            }
            Action::Look => f.write_str("look"),
            Action::Task(TaskOp::Add(text)) => {
                f.write_str("task ")?;
                write_quoted(f, text)
            }
            Action::Task(TaskOp::Done(n)) => write!(f, "task done {n}"),
            Action::Note(text) => {
                f.write_str("note ")?;
                write_quoted(f, text)
            }
            Action::Tool { name, args } => write!(f, "tool {name} {args}"),
            Action::Done => f.write_str("done"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_forms() {
        let click = Action::Click {
            target: Target::Pixel(Point::new(812, 377)),
            button: MouseButton::Left,
            count: 2,
        };
        assert_eq!(click.to_string(), "click @812,377 double");
        let chord = Chord::new(vec![Modifier::Shift, Modifier::Ctrl], Key::Char('s'));
        assert_eq!(Action::Key(chord).to_string(), "key ctrl+shift+s");
        let t = Action::Type {
            target: None,
            text: "say \"hi\"".into(),
        };
        assert_eq!(t.to_string(), r#"type "say \"hi\"""#);
    }

    #[test]
    fn risk_order_highest_wins() {
        assert!(RiskClass::Delete > RiskClass::Send);
        assert_eq!(RiskClass::Safe.max(RiskClass::Pay), RiskClass::Pay);
    }
}
