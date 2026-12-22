//! The Island's line to type a task in: the keyboard, the caret, recent tasks.

use wingmode_overlay::typing::Edit;
use wingmode_overlay::{Caret, IslandView};

use super::WingmodeApp;
use crate::widgets::reduced;

/// Where the caret is, and in which text: a task set by something else (a recent one, what was
/// said) puts it at the end.
#[derive(Default)]
pub struct Typing {
    text: String,
    caret: Caret,
    /// When it last moved. It shows for a moment before it blinks again.
    moved: f64,
}

impl WingmodeApp {
    /// The Island's typing field, with the keyboard.
    pub(super) fn open_typing(&mut self) {
        if !self.island_keys {
            self.shortcut.remember_front();
        }
        self.typing = true;
        self.take_keys = true;
    }

    pub(super) fn close_typing(&mut self) {
        self.typing = false;
        self.task.clear();
        self.typed.clear();
        self.recall = None;
        self.let_go_of_keys();
    }

    pub(super) fn typing_mode(&self) -> bool {
        (self.typing || !self.task.trim().is_empty())
            && self.hold.is_none()
            && !self.flying()
            && !self.voice.busy()
    }

    fn caret(&self) -> Caret {
        if self.line.text == self.task {
            self.line.caret
        } else {
            Caret::end_of(&self.task)
        }
    }

    pub(super) fn edit_task(&mut self, edit: &Edit, now: f64) {
        if !self.idle_mode() {
            return;
        }
        let mut caret = self.caret();
        let before = self.task.len();
        caret.apply(&mut self.task, edit);
        if matches!(edit, Edit::Insert(_)) {
            self.typing = true;
        }
        if matches!(edit, Edit::Insert(_)) || self.task.len() != before {
            self.typed = self.task.clone();
            self.recall = None;
        }
        self.line = Typing {
            text: self.task.clone(),
            caret,
            moved: now,
        };
    }

    /// Copies what is selected, and takes it away if `cut`.
    pub(super) fn copy_task(&mut self, ctx: &egui::Context, cut: bool, now: f64) {
        let selected = self.caret().selected();
        let Some(text) = self.task.get(selected).filter(|t| !t.is_empty()) else {
            return;
        };
        ctx.copy_text(text.to_string());
        if cut {
            self.edit_task(&Edit::Insert(String::new()), now);
        }
    }

    /// Like a shell: up walks back from the newest task (`recents[0]`), down comes forward and,
    /// past the newest, returns to what was typed.
    pub(super) fn recall_task(&mut self, up: bool) {
        if !self.idle_mode() || self.recents.is_empty() {
            return;
        }
        let last = self.recents.len() - 1;
        self.recall = match (self.recall, up) {
            (None, true) => Some(0),
            (None | Some(0), false) => None,
            (Some(i), true) => Some((i + 1).min(last)),
            (Some(i), false) => Some(i - 1),
        };
        self.task = match self.recall {
            Some(i) => self.recents[i].clone(),
            None => self.typed.clone(),
        };
        self.typing = true;
    }

    pub(super) fn typing_view(&self, now: f64) -> IslandView {
        let blink = (now - self.line.moved).rem_euclid(1.06) < 0.6;
        let empty = match self.notice(now) {
            Some(n) => n.text.clone(),
            None => "Type a task…".into(),
        };
        IslandView::Type {
            text: self.task.clone(),
            empty,
            focused: self.island_keys,
            caret_on: reduced() || blink,
            caret: self.caret(),
            live: self.settings.live,
            only: self.stay_in.clone(),
        }
    }
}
