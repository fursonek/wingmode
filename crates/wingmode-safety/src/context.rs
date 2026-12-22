//! What the rules can see around an action.

use crate::lists::*;
use crate::selection::Picked;
use crate::words::{mentions, norm};

/// An accessibility element, as far as the rules care.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Element {
    pub role: String,
    pub name: String,
    /// What a field shows. A cell of a file list shows the file's name.
    pub value: Option<String>,
    pub is_password: bool,
    /// Part of the web page rather than of the browser around it. `true` outside browsers.
    pub in_page: bool,
}

impl Default for Element {
    fn default() -> Self {
        Self {
            role: String::new(),
            name: String::new(),
            value: None,
            is_password: false,
            in_page: true,
        }
    }
}

/// What activating an element amounts to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// A button, link or menu item: pressing it does what it says.
    Acts,
    /// A tick box: only accepting terms matters.
    Ticks,
    /// A row, tab or tree item: pressing it selects it.
    Picks,
    /// Text goes here.
    Field,
    /// A label, picture or container. Web pages often draw buttons this way.
    Label,
}

impl Element {
    pub(crate) fn kind(&self) -> Kind {
        match self.role.as_str() {
            "button" | "splitbutton" | "menuitem" | "link" => Kind::Acts,
            "checkbox" | "radiobutton" => Kind::Ticks,
            "listitem" | "treeitem" | "tabitem" | "dataitem" => Kind::Picks,
            "edit" | "combobox" | "document" | "spinner" | "slider" => Kind::Field,
            _ => Kind::Label,
        }
    }

    pub(crate) fn is_field(&self) -> bool {
        self.kind() == Kind::Field
    }

    pub(crate) fn name_has(&self, stems: &[&str]) -> bool {
        let n = norm(&self.name);
        stems.iter().any(|s| n.contains(s))
    }

    /// Enter here only searches or goes to an address. "Message to research" does not: what
    /// comes first in the name is what the field is for.
    pub(crate) fn searches(&self) -> bool {
        let n = norm(&self.name);
        let first = |stems: &[&str]| stems.iter().filter_map(|s| n.find(s)).min();
        self.is_field()
            && first(SEARCH_STEMS).is_some_and(|s| first(MESSAGE_STEMS).is_none_or(|m| s < m))
    }

    /// The same in a chat, where a field may carry the name of a person or a channel ("Write to
    /// Findus"): the word has to stand at the start, or be all of the last one ("Type to
    /// search").
    pub(crate) fn searches_in_chat(&self) -> bool {
        let n = norm(&self.name);
        let words: Vec<&str> = n
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .collect();
        let starts = |w: &&str| SEARCH_STEMS.iter().any(|s| w.starts_with(s));
        self.searches()
            && (words.iter().take(2).any(starts)
                || words.last().is_some_and(|w| SEARCH_STEMS.contains(w)))
    }

    /// A password or a code goes in here: what is typed is neither shown nor written down. A
    /// letter or a file of code about passwords is not that.
    pub fn is_secret(&self) -> bool {
        self.is_password
            || (matches!(self.role.as_str(), "edit" | "combobox" | "spinner")
                && !self.searches()
                && !self.is_file()
                && mentions(&self.name, SECRET_WORDS).is_some())
    }

    /// Named like a file, as an editor names its text: `token.rs, Editor Group 1`.
    pub(crate) fn is_file(&self) -> bool {
        let name = self.name.split(',').next().unwrap_or_default().trim();
        let Some((stem, ending)) = name.rsplit_once('.') else {
            return false;
        };
        !name.contains(char::is_whitespace)
            && stem.contains(char::is_alphabetic)
            && (1..=5).contains(&ending.len())
            && ending.starts_with(|c: char| c.is_ascii_alphabetic())
            && ending.chars().all(|c| c.is_ascii_alphanumeric())
            && !matches!(ending, "com" | "net" | "org")
    }
}

/// What the rules can see around an action.
#[derive(Debug, Clone, Default)]
pub struct Context {
    /// Foreground executable, lowercase (`outlook.exe`). Empty when unknown.
    pub app: String,
    pub title: String,
    /// A console window, whatever program runs in it.
    pub console: bool,
    /// What the action lands on: the element it names, or what is under its point.
    pub element: Option<Element>,
    /// Where a drag starts. `None`: nobody could tell.
    pub dragged: Option<Element>,
    /// What has the keyboard, for keys and for typing without a target.
    pub focused: Option<Element>,
    /// The address of the web page in front, when there is one.
    pub page: Option<String>,
    /// There is a web page in front, and its address could not be read.
    pub page_unknown: bool,
    /// The words around the element: the dialog's text, for a plain "OK" or "Yes"; the rest
    /// of the row, for a file in a list.
    pub around: String,
    /// The current waypoint, for clicks on things the tree says nothing about.
    pub intent: String,
    /// A password field is on screen, so a Tab inside typed text may land in it.
    pub password_near: bool,
    /// What was typed into this window so far, as the gate saw it. `None`: nothing it saw.
    pub typed_here: Option<String>,
    /// What the box of a window that [takes commands](Self::takes_commands) shows now.
    pub shows: Option<String>,
    /// What is selected in this file manager, for the "Open" of its menu, as the gate saw it.
    pub picked: Option<Picked>,
    /// The menu of a file is open, as far as the gate saw.
    pub menu_open: bool,
    /// One more click opens what is there: one went to the same place a moment ago, or this
    /// file manager opens files at the first.
    pub again: bool,
}

impl Context {
    pub fn new(app: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            app: app.into().to_lowercase(),
            title: title.into(),
            ..Self::default()
        }
    }

    pub(crate) fn known(&self) -> bool {
        !self.app.is_empty()
    }

    pub(crate) fn app_in(&self, list: &[&str]) -> bool {
        list.contains(&self.app.as_str())
    }

    /// A window where Enter runs what stands on the line.
    pub fn is_terminal(&self) -> bool {
        self.console || self.app_in(TERMINALS)
    }

    /// Whether a Tab typed into `on` is a part of the text, a jump to the next cell or a word
    /// to complete, rather than a step to the next control.
    pub fn writes_tabs(&self, on: Option<&Element>) -> bool {
        if self.app_in(BROWSERS) {
            return self.host_in(EDITOR_HOSTS);
        }
        self.app_in(EDITORS)
            || self.app_in(SPREADSHEETS)
            || self.is_terminal()
            || on.is_some_and(|e| e.role == "document")
    }

    /// The page's host, without `www.`.
    fn host(&self) -> Option<&str> {
        let url = self.page.as_deref()?;
        let rest = url.split_once("://").map_or(url, |(_, r)| r);
        let host = rest.split(['/', '?', '#']).next()?;
        let host = host.rsplit('@').next()?;
        let host = host.split(':').next()?;
        let host = host.strip_prefix("www.").unwrap_or(host);
        (!host.is_empty()).then_some(host)
    }

    pub(crate) fn host_in(&self, list: &[&str]) -> bool {
        self.host().is_some_and(|h| {
            let h = h.to_ascii_lowercase();
            list.iter()
                .any(|l| h == *l || h.strip_suffix(l).is_some_and(|sub| sub.ends_with('.')))
        })
    }

    /// The deny-list entry the page in front matches.
    pub(crate) fn denied_page(&self) -> Option<&'static str> {
        let url = self.page.as_deref()?.to_ascii_lowercase();
        DENY_PAGES.iter().copied().find(|p| {
            if p.contains(['/', ':']) {
                url.starts_with(p)
            } else {
                self.host_in(&[p])
            }
        })
    }

    /// A short name for the app, for questions: the web page's host, else the last part of the
    /// title, else the executable without `.exe`.
    pub fn app_name(&self) -> String {
        if self.app_in(BROWSERS)
            && let Some(h) = self.host().filter(|h| h.contains('.') && h.len() <= 40)
        {
            return h.to_string();
        }
        if let Some(last) = self.title.rsplit(" - ").next()
            && !last.trim().is_empty()
            && last.len() <= 40
        {
            return last.trim().to_string();
        }
        let stem = self.app.trim_end_matches(".exe");
        if stem.is_empty() {
            "this window".into()
        } else {
            stem.to_string()
        }
    }
}
