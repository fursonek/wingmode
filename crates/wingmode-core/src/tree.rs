//! The accessibility tree as the pilot sees it: one flat, numbered list per snapshot.

use std::fmt::Write as _;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::geometry::{Point, Rect};

/// One element of a snapshot. `id` is the `eN` the model uses.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiElement {
    pub id: u32,
    /// Lowercase role: `button`, `edit`, `menuitem`, …
    pub role: String,
    pub name: String,
    /// The current value of an edit or similar; never set for password fields.
    pub value: Option<String>,
    /// Physical pixels on the virtual desktop.
    pub bounds: Rect,
    pub enabled: bool,
    pub focused: bool,
    pub is_password: bool,
}

impl UiElement {
    pub fn center(&self) -> Point {
        Point::new(
            self.bounds.x + self.bounds.w / 2,
            self.bounds.y + self.bounds.h / 2,
        )
    }

    /// Roles a person can act on.
    pub fn actionable(&self) -> bool {
        matches!(
            self.role.as_str(),
            "button"
                | "checkbox"
                | "combobox"
                | "edit"
                | "link"
                | "listitem"
                | "menuitem"
                | "radiobutton"
                | "tabitem"
                | "treeitem"
                | "splitbutton"
                | "document"
                | "dataitem"
                | "slider"
                | "spinner"
        )
    }
}

/// The foreground window's elements, in document order.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiSnapshot {
    /// Executable, lowercase.
    pub app: String,
    pub title: String,
    pub window: Rect,
    pub elements: Vec<UiElement>,
    /// The element cap was hit.
    pub truncated: bool,
    /// How long the snapshot took.
    pub took_ms: u32,
}

/// At least this many named, enabled, actionable elements make a tree worth flying by.
pub const RICH_TREE: usize = 5;

const MAX_TEXT: usize = 80;
/// The text of an edit field or document is what the model reads and checks: keep much more
/// of it, line breaks shown as \n.
const MAX_DOC_TEXT: usize = 2000;

fn clip(s: &str) -> String {
    clip_to(&s.replace(['\n', '\r', '\t'], " "), MAX_TEXT)
}

fn clip_to(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(max - 1).collect();
        t.push('…');
        t
    }
}

fn has_scheme(v: &str) -> bool {
    let v = v.to_ascii_lowercase();
    [
        "http://",
        "https://",
        "file://",
        "chrome:",
        "edge:",
        "brave:",
        "opera:",
        "vivaldi:",
        "about:",
        "view-source:",
    ]
    .iter()
    .any(|s| v.starts_with(s))
}

/// An address bar without the scheme: `mail.google.com/mail/u/0/#inbox`.
fn looks_like_host(v: &str) -> bool {
    let host = v.split(['/', '?', '#', ':']).next().unwrap_or_default();
    host.contains('.')
        && !host.starts_with('.')
        && !host.ends_with('.')
        && !v.contains(char::is_whitespace)
        && host
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '.' | '-'))
}

fn clip_doc(s: &str) -> String {
    let s = s
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\n', "\\n")
        .replace('\t', " ")
        .replace('"', "\\\"");
    clip_to(&s, MAX_DOC_TEXT)
}

impl UiSnapshot {
    pub fn get(&self, id: u32) -> Option<&UiElement> {
        self.elements.iter().find(|e| e.id == id)
    }

    /// Enough named, enabled, actionable elements to act by id without a screenshot.
    pub fn is_rich(&self) -> bool {
        self.elements
            .iter()
            .filter(|e| e.enabled && e.actionable() && !e.name.trim().is_empty())
            .count()
            >= RICH_TREE
    }

    /// The same element in a newer snapshot: same role and name, nearest to where it was.
    pub fn find_again(&self, old: &UiElement) -> Option<&UiElement> {
        let (cx, cy) = (old.center().x, old.center().y);
        self.elements
            .iter()
            .filter(|e| e.role == old.role && e.name == old.name)
            .min_by_key(|e| {
                let c = e.center();
                (c.x - cx).abs() + (c.y - cy).abs()
            })
    }

    /// The compact text form sent to the model, one line per element.
    pub fn compact(&self) -> String {
        let mut s = String::with_capacity(64 + self.elements.len() * 32);
        let _ = writeln!(
            s,
            "window \"{}\" app {} {}x{}",
            clip(&self.title),
            self.app,
            self.window.w,
            self.window.h
        );
        for e in &self.elements {
            let _ = write!(s, "e{} {}", e.id, e.role);
            if !e.name.is_empty() {
                let _ = write!(s, " \"{}\"", clip(&e.name));
            }
            if let Some(v) = e.value.as_deref().filter(|v| !v.is_empty())
                && v != e.name
            {
                let v = if matches!(e.role.as_str(), "edit" | "document") {
                    clip_doc(v)
                } else {
                    clip(v)
                };
                let _ = write!(s, " = \"{v}\"");
            }
            if e.focused {
                s.push_str(" focused");
            }
            if !e.enabled {
                s.push_str(" disabled");
            }
            if e.is_password {
                s.push_str(" password");
            }
            s.push('\n');
        }
        if self.truncated {
            s.push_str("(more elements not listed)\n");
        }
        s
    }
}

/// A source of accessibility snapshots for the foreground window.
pub trait UiTree {
    fn snapshot(&mut self, budget: Duration) -> Result<UiSnapshot>;

    /// Attempts to invoke/toggle `el` directly via accessibility patterns (e.g. UIA `Invoke`
    /// or `Toggle`) without moving the mouse. Returns `Ok(true)` when handled natively.
    fn try_invoke(&mut self, _el: &UiElement) -> Result<bool> {
        Ok(false)
    }

    /// Attempts to write `text` directly into `el` via accessibility patterns (e.g. UIA
    /// `ValuePattern::SetValue`) without synthetic keystrokes. Returns `Ok(true)` when handled.
    fn try_set_value(&mut self, _el: &UiElement, _text: &str) -> Result<bool> {
        Ok(false)
    }

    /// Attempts to give keyboard focus to `el` directly through the accessibility API before
    /// falling back to synthetic keystrokes. Returns `Ok(true)` when focused natively.
    fn try_focus(&mut self, _el: &UiElement) -> Result<bool> {
        Ok(false)
    }
}

impl<T: UiTree + ?Sized> UiTree for Box<T> {
    fn snapshot(&mut self, budget: Duration) -> Result<UiSnapshot> {
        (**self).snapshot(budget)
    }
    fn try_invoke(&mut self, el: &UiElement) -> Result<bool> {
        (**self).try_invoke(el)
    }
    fn try_set_value(&mut self, el: &UiElement, text: &str) -> Result<bool> {
        (**self).try_set_value(el, text)
    }
    fn try_focus(&mut self, el: &UiElement) -> Result<bool> {
        (**self).try_focus(el)
    }
}

/// No accessibility tree: every step uses pixels.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoTree;

impl UiTree for NoTree {
    fn snapshot(&mut self, _: Duration) -> Result<UiSnapshot> {
        Ok(UiSnapshot::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn el(id: u32, role: &str, name: &str) -> UiElement {
        UiElement {
            id,
            role: role.into(),
            name: name.into(),
            bounds: Rect::new(10 * id as i32, 0, 10, 10),
            enabled: true,
            ..UiElement::default()
        }
    }

    #[test]
    fn compact_form() {
        let mut snap = UiSnapshot {
            app: "notepad.exe".into(),
            title: "Untitled - Notepad".into(),
            window: Rect::new(0, 0, 1200, 800),
            elements: vec![el(1, "menuitem", "File"), el(2, "document", "Text editor")],
            ..UiSnapshot::default()
        };
        snap.elements[1].focused = true;
        snap.elements[1].value = Some("hello".into());
        assert_eq!(
            snap.compact(),
            "window \"Untitled - Notepad\" app notepad.exe 1200x800\n\
             e1 menuitem \"File\"\n\
             e2 document \"Text editor\" = \"hello\" focused\n"
        );
        assert!(!snap.is_rich());
        for i in 3..6 {
            snap.elements.push(el(i, "button", "Ok"));
        }
        assert!(snap.is_rich());
    }

    #[test]
    fn finds_an_element_again() {
        let a = UiSnapshot {
            elements: vec![el(1, "button", "Save"), el(2, "button", "Save")],
            ..UiSnapshot::default()
        };
        let b = UiSnapshot {
            elements: vec![el(7, "button", "Cancel"), el(8, "button", "Save")],
            ..UiSnapshot::default()
        };
        assert_eq!(b.find_again(&a.elements[1]).map(|e| e.id), Some(8));
        assert!(b.find_again(&el(1, "edit", "Name")).is_none());
    }
}
