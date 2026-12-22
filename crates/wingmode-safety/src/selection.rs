//! What stands selected in a file manager, and where the last click went. "Open" in a menu, or
//! the second of two single clicks, starts a program as surely as a double click.

use std::time::{Duration, Instant};

use wingmode_core::{Action, Chord, Key, Modifier, MouseButton, Target};

use crate::commands::is_program;
use crate::context::{Context, Element, Kind};
use crate::lists::FILE_MANAGERS;

/// What is selected, when opening it could run a program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Picked {
    /// This program.
    Program(String),
    /// Several files, and nobody looked at each.
    Several,
}

/// Two clicks closer than this count as a double click. Windows itself allows up to 0.9 s, and
/// the pointer has to travel first.
const DOUBLE_CLICK: Duration = Duration::from_secs(2);
/// How far apart two points may be and still be the same place, in pixels.
const SLACK: i32 = 12;

/// Whether `a` and `b` are the same place, give or take a few pixels.
pub(crate) fn same_place(a: Target, b: Target) -> bool {
    match (a, b) {
        (Target::Pixel(a), Target::Pixel(b)) => {
            (a.x - b.x).abs() <= SLACK && (a.y - b.y).abs() <= SLACK
        }
        _ => a == b,
    }
}

/// Where `a` clicks with the left button: a click, typing at a place, which clicks there first,
/// and a drag that ends where it began.
pub(crate) fn clicks(a: &Action) -> Option<Target> {
    match a {
        Action::Click {
            target,
            button: MouseButton::Left,
            ..
        } => Some(*target),
        Action::Type { target, .. } => *target,
        Action::Drag { from, to } if same_place(*from, *to) => Some(*to),
        _ => None,
    }
}

/// Where a left click went.
#[derive(Debug)]
struct LastClick {
    title: String,
    target: Target,
    /// Role and name of what was there.
    on: Option<(String, String)>,
    at: Instant,
}

/// Kept by the gate from one action to the next.
#[derive(Debug, Default)]
pub(crate) struct Selection {
    /// The window's title, and what is selected in it.
    picked: Option<(String, Picked)>,
    /// The title of the window where a menu was opened.
    menu: Option<String>,
    clicked: Option<LastClick>,
}

fn role_and_name(ctx: &Context) -> Option<(String, String)> {
    let e = ctx.element.as_ref()?;
    Some((e.role.clone(), e.name.clone()))
}

/// The row of a file manager, as something to open.
fn as_picked(row: &Element, ctx: &Context) -> Option<Picked> {
    is_program(row, ctx).then(|| Picked::Program(file_name(row)))
}

/// A file as its list shows it: the row's own name, or the text of its first cell.
fn file_name(e: &Element) -> String {
    match &e.value {
        Some(v) if e.role == "edit" => v.clone(),
        _ => e.name.clone(),
    }
}

fn moves(c: &Chord) -> bool {
    let arrows = matches!(c.key, Key::Up | Key::Down | Key::Left | Key::Right);
    arrows || matches!(c.key, Key::Home | Key::End | Key::PageUp | Key::PageDown)
}

/// Whether `c` adds to what is selected.
fn selects_more(c: &Chord) -> bool {
    (moves(c) && c.has(Modifier::Shift)) || (c.key == Key::Char('a') && c.has(Modifier::Ctrl))
}

/// Whether `c` leaves one file selected: an arrow, or the first letter of a name.
fn selects_one(c: &Chord) -> bool {
    c.mods.is_empty() && (moves(c) || matches!(c.key, Key::Char(_)))
}

impl Selection {
    /// What is selected in the window of `ctx`.
    pub fn picked(&self, ctx: &Context) -> Option<Picked> {
        let (title, picked) = self.picked.as_ref()?;
        (*title == ctx.title).then(|| picked.clone())
    }

    /// Whether the menu of a file is open in the window of `ctx`.
    pub fn menu_open(&self, ctx: &Context) -> bool {
        self.menu.as_ref().is_some_and(|title| *title == ctx.title)
    }

    /// Whether `a` clicks where a click went a moment before.
    pub fn again(&self, a: &Action, ctx: &Context) -> bool {
        let Some(target) = clicks(a) else {
            return false;
        };
        self.clicked.as_ref().is_some_and(|c| {
            let same = match (&c.on, role_and_name(ctx)) {
                (Some(then), Some(now)) => *then == now,
                _ => same_place(c.target, target),
            };
            same && c.title == ctx.title && c.at.elapsed() < DOUBLE_CLICK
        })
    }

    /// Keeps up with what `a` does to the selection.
    pub fn follow(&mut self, a: &Action, ctx: &Context) {
        if let Some(target) = clicks(a) {
            self.clicked = Some(LastClick {
                title: ctx.title.clone(),
                target,
                on: role_and_name(ctx),
                at: Instant::now(),
            });
        }
        if matches!(a, Action::Focus(_) | Action::Open(_)) {
            *self = Self::default();
            return;
        }
        if !ctx.app_in(FILE_MANAGERS) {
            return;
        }
        let opens_menu = match a {
            Action::Click { button, .. } => *button == MouseButton::Right,
            Action::Key(c) => c.key == Key::F(10) && c.has(Modifier::Shift),
            _ => false,
        };
        // An arrow moves within the menu; anything else ends it.
        let stays = matches!(a, Action::Key(c) if moves(c)) || !a.is_input();
        if opens_menu || !stays {
            self.menu = opens_menu.then(|| ctx.title.clone());
        }
        let several = self.picked(ctx) == Some(Picked::Several);
        let now = match a {
            // A button or a menu item works on what is selected and leaves it so.
            _ if matches!(a, Action::Click { .. }) || clicks(a).is_some() => match &ctx.element {
                Some(e) if e.kind() == Kind::Acts => return,
                Some(e) => as_picked(e, ctx),
                None => None,
            },
            // A frame drawn around files selects them; a file that is moved is selected itself.
            Action::Drag { .. } => match &ctx.dragged {
                Some(e) if e.kind() == Kind::Picks => as_picked(e, ctx),
                _ => Some(Picked::Several),
            },
            Action::Key(c) => match &ctx.focused {
                Some(e) if e.is_field() => return,
                _ if selects_more(c) => Some(Picked::Several),
                // The row that has the keyboard; the menu a key opens is about that one.
                Some(e) if e.kind() == Kind::Picks && (!several || selects_one(c)) => {
                    as_picked(e, ctx)
                }
                _ => return,
            },
            _ => return,
        };
        self.picked = now.map(|p| (ctx.title.clone(), p));
    }
}
