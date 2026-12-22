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

    /// Enough named, enabled, actionable elements to act by id without a screenshot, and no
    /// big part of the window the tree says nothing about.
    pub fn is_rich(&self) -> bool {
        self.elements
            .iter()
            .filter(|e| e.enabled && e.actionable() && !e.name.trim().is_empty())
            .count()
            >= RICH_TREE
            && !self.hollow()
    }

    /// A pane or list covering a quarter of the window or more, with nothing inside it: a
    /// canvas, a game, or a file list an add-on draws itself (a GPU-drawn Explorer view). The
    /// tree is blind there, however many buttons it lists around it.
    pub fn hollow(&self) -> bool {
        let window = self.window.area();
        if window <= 0 {
            return false;
        }
        self.elements.iter().any(|p| {
            matches!(
                p.role.as_str(),
                "pane" | "list" | "custom" | "table" | "datagrid" | "group"
            ) && p.bounds.area() * 4 >= window
                && !self.elements.iter().any(|e| {
                    e.id != p.id
                        && e.bounds.area() < p.bounds.area()
                        && p.bounds.contains(e.center())
                })
        })
    }

    /// The smallest listed element under `p`, a control before the text or pane around it.
    pub fn hit(&self, p: Point) -> Option<&UiElement> {
        let under = || self.elements.iter().filter(|e| e.bounds.contains(p));
        under()
            .filter(|e| e.actionable() && e.role != "document")
            .min_by_key(|e| e.bounds.area())
            .or_else(|| under().min_by_key(|e| e.bounds.area()))
    }

    /// The element with the keyboard when the snapshot was taken.
    pub fn focused(&self) -> Option<&UiElement> {
        self.elements.iter().rev().find(|e| e.focused)
    }

    /// The web pages in this window and where each one is, the largest first: a browser can show
    /// two side by side. A frame within a page is a part of it.
    fn pages(&self) -> Vec<(Rect, &str)> {
        let mut all: Vec<(Rect, &str)> = self
            .elements
            .iter()
            .filter(|e| e.role == "document")
            .filter_map(|e| Some((e.bounds, e.value.as_deref()?.trim())))
            .filter(|(_, v)| has_scheme(v))
            .collect();
        all.sort_by_key(|(r, _)| std::cmp::Reverse(r.area()));
        let mut pages: Vec<(Rect, &str)> = Vec::new();
        for (r, url) in all {
            if !pages.iter().any(|(page, _)| page.contains(r.center())) {
                pages.push((r, url));
            }
        }
        pages
    }

    /// The addresses of the web pages in this window, the largest page first: what
    /// [`page_url`](Self::page_url) says, and any page beside it.
    pub fn page_urls(&self) -> Vec<&str> {
        let pages = self.pages();
        if pages.is_empty() {
            return self.page_url().into_iter().collect();
        }
        pages.into_iter().map(|(_, url)| url).collect()
    }

    /// The address of the web page at `p`, or of the largest one when none is there.
    pub fn page_url_at(&self, p: Point) -> Option<&str> {
        let pages = self.pages();
        let there = pages.iter().find(|(r, _)| r.contains(p));
        there.map(|(_, url)| *url).or_else(|| self.page_url())
    }

    /// The address of the web page in this window: a page's document carries its own URL,
    /// otherwise the address bar above it shows one.
    pub fn page_url(&self) -> Option<&str> {
        let doc = self.pages().first().map(|(_, v)| *v);
        doc.or_else(|| {
            let page_top = self
                .elements
                .iter()
                .filter(|e| e.role == "document")
                .map(|e| e.bounds.y)
                .min()
                .unwrap_or(i32::MAX);
            self.elements
                .iter()
                .filter(|e| {
                    matches!(e.role.as_str(), "edit" | "combobox") && e.center().y < page_top
                })
                .filter_map(|e| Some(e.value.as_deref()?.trim()))
                .find(|v| has_scheme(v) || looks_like_host(v))
        })
    }

    /// Whether `e` is part of the web page rather than the browser around it (tabs, address
    /// bar, menus). `true` when the page's own element is not listed.
    pub fn in_page(&self, e: &UiElement) -> bool {
        let mut docs = self
            .elements
            .iter()
            .filter(|d| d.role == "document")
            .peekable();
        docs.peek().is_none() || docs.any(|d| d.bounds.contains(e.center()))
    }

    /// The words around `p`: the window title, then the names of what stands near it. This is
    /// what a plain "OK" or "Yes" there would be agreeing to.
    pub fn around(&self, p: Point) -> String {
        const WIDE: i32 = 420;
        const ABOVE: i32 = 360;
        const BELOW: i32 = 60;
        const MAX: usize = 1200;
        let near = Rect::new(p.x - WIDE, p.y - ABOVE, 2 * WIDE, ABOVE + BELOW);
        let mut s = clip(&self.title);
        for e in &self.elements {
            if s.len() >= MAX {
                break;
            }
            if e.name.is_empty()
                || matches!(
                    e.role.as_str(),
                    "document" | "menuitem" | "tabitem" | "treeitem"
                )
                || !near.contains(e.center())
                || e.bounds.contains(p)
            {
                continue;
            }
            s.push('\n');
            s.push_str(&clip_to(&e.name, 200));
        }
        s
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

    /// The first line of [`compact`](Self::compact): which window this is.
    pub fn headline(&self) -> String {
        format!(
            "window \"{}\" app {} {}x{}\n",
            clip(&self.title),
            self.app,
            self.window.w,
            self.window.h
        )
    }

    /// The compact text form sent to the model, one line per element.
    pub fn compact(&self) -> String {
        let mut s = self.headline();
        s.reserve(self.elements.len() * 32);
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

/// A window on the desktop.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowInfo {
    /// Executable, lowercase.
    pub app: String,
    pub title: String,
    /// The window in front.
    pub front: bool,
    pub minimized: bool,
    /// Physical pixels on the virtual desktop, for keeping private windows out of screenshots.
    pub bounds: Rect,
    /// A dialog, a palette, a menu, the taskbar: not a window to switch to, so the model does
    /// not hear of it. A private app's are blacked out all the same.
    pub minor: bool,
    /// What is behind it may show through, so it does not cover a private window.
    pub see_through: bool,
    /// A console window, whatever program runs in it.
    pub console: bool,
    /// The rules keep Wingmode out of it.
    pub private: bool,
    /// The platform's own number for it.
    #[serde(skip)]
    pub handle: isize,
}

/// The parts of private windows that show on screen, to black out: each private window less
/// what the windows in front of it cover. `windows` is front first.
pub fn hidden_parts(windows: &[WindowInfo]) -> Vec<Rect> {
    let mut out = Vec::new();
    let mut in_front: Vec<Rect> = Vec::new();
    for w in windows.iter().filter(|w| !w.minimized) {
        if w.private {
            let mut parts = vec![w.bounds];
            for f in &in_front {
                parts = parts.iter().flat_map(|p| p.minus(f)).collect();
            }
            out.extend(parts);
        } else if !w.minor && !w.see_through {
            in_front.push(w.bounds);
        }
    }
    out
}

/// Most windows listed to the model.
const MAX_WINDOWS: usize = 15;

/// The open windows as one line each, front first, for the model. A private one is listed
/// without its title.
pub fn windows_text(windows: &[WindowInfo]) -> String {
    let mut s = String::new();
    for w in windows.iter().filter(|w| !w.minor).take(MAX_WINDOWS) {
        if w.private {
            let _ = write!(s, "- {} (private: you cannot see or use it)", w.app);
        } else {
            let _ = write!(s, "- {} \"{}\"", w.app, clip(&w.title));
        }
        if w.front {
            s.push_str(" (in front)");
        }
        if w.minimized {
            s.push_str(" (minimized)");
        }
        s.push('\n');
    }
    s
}

/// A source of accessibility snapshots for the foreground window.
pub trait UiTree {
    fn snapshot(&mut self, budget: Duration) -> Result<UiSnapshot>;

    /// What is on screen at `p` right now, in any window: the control a click there would
    /// press. `Ok(None)` when the platform cannot tell.
    fn element_at(&mut self, _p: Point) -> Result<Option<UiElement>> {
        Ok(None)
    }

    /// The element that has the keyboard right now. `Ok(None)` when the platform cannot tell.
    fn focused(&mut self) -> Result<Option<UiElement>> {
        Ok(None)
    }

    /// The visible top-level windows, front first (not Wingmode's own).
    fn windows(&mut self) -> Vec<WindowInfo> {
        Vec::new()
    }

    /// The window a click at `p` would go to, Wingmode's own included. `None` when the
    /// platform cannot tell.
    fn window_at(&mut self, _p: Point) -> Option<WindowInfo> {
        None
    }

    /// The addresses of the web pages in `w`, a browser's window that is not in front: one, or
    /// two side by side. None when they cannot be read.
    fn pages_in(&mut self, _w: &WindowInfo) -> Vec<String> {
        Vec::new()
    }

    /// Whether one click opens a file, as a setting of the file manager can have it.
    fn opens_on_click(&mut self) -> bool {
        false
    }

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
    fn element_at(&mut self, p: Point) -> Result<Option<UiElement>> {
        (**self).element_at(p)
    }
    fn focused(&mut self) -> Result<Option<UiElement>> {
        (**self).focused()
    }
    fn windows(&mut self) -> Vec<WindowInfo> {
        (**self).windows()
    }
    fn window_at(&mut self, p: Point) -> Option<WindowInfo> {
        (**self).window_at(p)
    }
    fn pages_in(&mut self, w: &WindowInfo) -> Vec<String> {
        (**self).pages_in(w)
    }
    fn opens_on_click(&mut self) -> bool {
        (**self).opens_on_click()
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
    fn an_empty_list_area_makes_the_tree_thin() {
        let at = |id, role: &str, name: &str, r: Rect| UiElement {
            bounds: r,
            ..el(id, role, name)
        };
        // Explorer with its file list drawn by an add-on: buttons all round, nothing in the list.
        let mut snap = UiSnapshot {
            app: "explorer.exe".into(),
            window: Rect::new(0, 0, 1000, 640),
            elements: vec![
                at(1, "button", "Back", Rect::new(10, 10, 30, 30)),
                at(2, "button", "Forward", Rect::new(50, 10, 30, 30)),
                at(3, "button", "Up", Rect::new(90, 10, 30, 30)),
                at(4, "edit", "Search", Rect::new(700, 10, 280, 30)),
                at(5, "treeitem", "Desktop", Rect::new(10, 100, 180, 24)),
                at(6, "pane", "Shell folder view", Rect::new(200, 60, 790, 560)),
            ],
            ..UiSnapshot::default()
        };
        assert!(snap.hollow());
        assert!(!snap.is_rich());
        // The native view lists its items inside the pane.
        snap.elements.push(at(
            7,
            "listitem",
            "02 Minecraft Servers",
            Rect::new(210, 90, 400, 24),
        ));
        assert!(!snap.hollow());
        assert!(snap.is_rich());
    }

    #[test]
    fn the_control_under_a_point_wins_over_its_label() {
        let at = |id, role: &str, name: &str, r: Rect| UiElement {
            bounds: r,
            ..el(id, role, name)
        };
        let snap = UiSnapshot {
            elements: vec![
                at(1, "document", "Inbox", Rect::new(0, 80, 1000, 700)),
                at(2, "button", "Send", Rect::new(100, 100, 80, 30)),
                at(3, "text", "Send", Rect::new(120, 105, 40, 20)),
            ],
            ..UiSnapshot::default()
        };
        assert_eq!(snap.hit(Point::new(130, 110)).map(|e| e.id), Some(2));
        assert_eq!(snap.hit(Point::new(600, 400)).map(|e| e.id), Some(1));
        assert!(snap.hit(Point::new(600, 10)).is_none());
    }

    #[test]
    fn the_page_address_comes_from_the_page_or_the_address_bar() {
        let mut page = el(2, "document", "Inbox");
        page.bounds = Rect::new(0, 80, 1000, 700);
        let mut bar = el(1, "edit", "Address and search bar");
        bar.bounds = Rect::new(100, 40, 600, 30);
        bar.value = Some("mail.google.com/mail/u/0/#inbox".into());
        let mut snap = UiSnapshot {
            elements: vec![bar, page],
            ..UiSnapshot::default()
        };
        assert_eq!(snap.page_url(), Some("mail.google.com/mail/u/0/#inbox"));
        assert!(!snap.in_page(&snap.elements[0]));
        snap.elements[1].value = Some("https://mail.google.com/mail/u/0/".into());
        assert_eq!(snap.page_url(), Some("https://mail.google.com/mail/u/0/"));
        // Something being searched for is not an address.
        snap.elements[1].value = None;
        snap.elements[0].value = Some("flour price 3.61 zl".into());
        assert_eq!(snap.page_url(), None);
    }

    #[test]
    fn a_plain_yes_is_read_with_the_words_around_it() {
        let at = |id, role: &str, name: &str, r: Rect| UiElement {
            bounds: r,
            ..el(id, role, name)
        };
        let snap = UiSnapshot {
            title: "Confirm".into(),
            elements: vec![
                at(
                    1,
                    "text",
                    "Delete 3 files for good?",
                    Rect::new(400, 300, 300, 20),
                ),
                at(2, "button", "Yes", Rect::new(420, 400, 80, 30)),
                at(3, "text", "Weather", Rect::new(2400, 300, 100, 20)),
            ],
            ..UiSnapshot::default()
        };
        let words = snap.around(Point::new(460, 415));
        assert_eq!(words, "Confirm\nDelete 3 files for good?");
    }

    #[test]
    fn private_windows_are_blacked_out_only_where_they_show() {
        let w = |app: &str, title: &str, bounds| WindowInfo {
            app: app.into(),
            title: title.into(),
            bounds,
            private: app == "keepassxc.exe",
            ..WindowInfo::default()
        };
        let windows = [
            w("notepad.exe", "Notes", Rect::new(0, 0, 100, 100)),
            w("keepassxc.exe", "Vault", Rect::new(50, 0, 100, 100)),
        ];
        assert_eq!(hidden_parts(&windows), [Rect::new(100, 0, 50, 100)]);
        let text = windows_text(&windows);
        assert!(text.contains("- notepad.exe \"Notes\"\n"), "{text}");
        assert!(!text.contains("Vault"), "{text}");
        // Behind a window that covers it, nothing needs hiding.
        let mut covered = [
            w("chrome.exe", "News", Rect::new(0, 0, 500, 500)),
            w("keepassxc.exe", "Vault", Rect::new(50, 0, 100, 100)),
        ];
        assert!(hidden_parts(&covered).is_empty());
        // A window that lets what is behind it through covers nothing.
        covered[0].see_through = true;
        assert_eq!(hidden_parts(&covered), [Rect::new(50, 0, 100, 100)]);
        // A dialog is not listed, and hidden like the rest of its app.
        covered[0].see_through = false;
        covered.rotate_left(1);
        covered[0].minor = true;
        assert_eq!(hidden_parts(&covered), [Rect::new(50, 0, 100, 100)]);
        assert_eq!(windows_text(&covered), "- chrome.exe \"News\"\n");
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
