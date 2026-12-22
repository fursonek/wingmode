//! The island as a line to type in: the text, its caret and what is selected.

use std::ops::Range;

use wingmode_theme::Rgb;

use super::canvas::mid;
use super::groups::Pen;
use super::pieces::{icon_mic, icon_up};
use super::{AMBER, ICE, IslandHit, IslandView, KEY_BG, MAX_W, VOLT, WHITE};
use crate::text::Face;

/// Where the caret goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Left,
    Right,
    WordLeft,
    WordRight,
    Start,
    End,
    /// To this byte of the text: a click.
    To(usize),
}

/// One change to the line, or to where its caret is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Edit {
    /// In place of what is selected.
    Insert(String),
    /// Take away what is selected, or from the caret to there.
    Erase(Step),
    /// With `true`, what is passed over gets selected.
    Move(Step, bool),
    SelectAll,
}

/// The caret, and the other end of the selection (the same place when nothing is selected).
/// Both are byte positions in the text.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Caret {
    pub at: usize,
    pub from: usize,
}

impl Caret {
    pub fn end_of(text: &str) -> Self {
        Self {
            at: text.len(),
            from: text.len(),
        }
    }

    pub fn selected(self) -> Range<usize> {
        self.at.min(self.from)..self.at.max(self.from)
    }

    /// Inside `text` and between two of its characters, whatever happened to the text.
    fn kept_in(self, text: &str) -> Self {
        let fit = |i: usize| text.floor_char_boundary(i.min(text.len()));
        Self {
            at: fit(self.at),
            from: fit(self.from),
        }
    }

    pub fn apply(&mut self, text: &mut String, edit: &Edit) {
        *self = self.kept_in(text);
        let mut cut = self.selected();
        match edit {
            Edit::Insert(new) => {
                text.replace_range(cut.clone(), new);
                self.at = cut.start + new.len();
                self.from = self.at;
            }
            Edit::Erase(step) => {
                if cut.is_empty() {
                    let to = go(text, self.at, *step);
                    cut = to.min(self.at)..to.max(self.at);
                }
                self.at = cut.start;
                self.from = self.at;
                text.replace_range(cut, "");
            }
            Edit::Move(step, select) => {
                self.at = match step {
                    // An arrow without Shift leaves a selection at its near side.
                    Step::Left if !select && !cut.is_empty() => cut.start,
                    Step::Right if !select && !cut.is_empty() => cut.end,
                    _ => go(text, self.at, *step),
                };
                if !select {
                    self.from = self.at;
                }
            }
            Edit::SelectAll => {
                *self = Self {
                    at: text.len(),
                    from: 0,
                }
            }
        }
    }
}

fn go(text: &str, at: usize, step: Step) -> usize {
    let before = || text[..at].chars().rev();
    let after = || text[at..].chars();
    let len = |it: &mut dyn Iterator<Item = char>| it.map(char::len_utf8).sum::<usize>();
    match step {
        Step::Left => at - len(&mut before().take(1)),
        Step::Right => at + len(&mut after().take(1)),
        Step::WordLeft => {
            let gap = len(&mut before().take_while(|c| !c.is_alphanumeric()));
            let word = text[..at - gap].chars().rev();
            at - gap - len(&mut word.take_while(|c| c.is_alphanumeric()))
        }
        Step::WordRight => {
            let word = len(&mut after().take_while(|c| c.is_alphanumeric()));
            let gap = text[at + word..].chars();
            at + word + len(&mut gap.take_while(|c| !c.is_alphanumeric()))
        }
        Step::Start => 0,
        Step::End => text.len(),
        Step::To(i) => text.floor_char_boundary(i.min(text.len())),
    }
}

/// The parts of the typing island, in logical pixels from its left edge.
struct Field {
    face: Face,
    x: f32,
    w: f32,
    chip: String,
    chip_x: f32,
    chip_w: f32,
    mic_x: f32,
    send_x: f32,
}

const CHIP: fn() -> Face = || Face::bold(11.5);
/// A line longer than the field fades out over this much of its ends.
const FADE: f32 = 22.0;

fn field(live: bool, only: Option<&str>) -> Field {
    let x = 46.0;
    let send_x = MAX_W - 8.0 - 17.0;
    let mic_x = send_x - 38.0;
    let mode = if live { "Live" } else { "Preview" };
    let chip = match only {
        Some(app) => CHIP().fit(&format!("{mode} · {app}"), 130.0),
        None => mode.to_string(),
    };
    let chip_w = CHIP().width(&chip) + 16.0;
    let chip_x = mic_x - 17.0 - 8.0 - chip_w;
    Field {
        face: Face::sans(15.5),
        x,
        w: chip_x - 10.0 - x,
        chip,
        chip_x,
        chip_w,
        mic_x,
        send_x,
    }
}

impl Field {
    /// The part of a long line that shows: always the caret, with some of what follows it.
    fn seen(&self, text: &str, at: usize) -> Range<usize> {
        let f = &self.face;
        if f.width(text) <= self.w {
            return 0..text.len();
        }
        let ahead = f.width(&text[at..]).min(self.w * 0.25);
        let start = at - f.tail_fit(&text[..at], self.w - ahead).len();
        let mut end = start;
        for c in text[start..].chars() {
            let next = end + c.len_utf8();
            if next > at && f.width(&text[start..next]) > self.w {
                break;
            }
            end = next;
        }
        start..end
    }
}

/// The place in the text nearest to `x`, counted from the island's left edge.
pub fn text_at(view: &IslandView, x: f32) -> Option<usize> {
    let IslandView::Type {
        text,
        caret,
        live,
        only,
        ..
    } = view
    else {
        return None;
    };
    let fld = field(*live, only.as_deref());
    let seen = fld.seen(text, caret.kept_in(text).at);
    let mut before = 0.0;
    for (i, c) in text[seen.clone()].char_indices() {
        let next = i + c.len_utf8();
        let after = fld.face.width(&text[seen.start..seen.start + next]);
        if x - fld.x < (before + after) / 2.0 {
            return Some(seen.start + i);
        }
        before = after;
    }
    Some(seen.end)
}

pub(super) fn draw(p: &mut Pen, view: &IslandView) {
    let IslandView::Type {
        text,
        empty,
        focused,
        caret_on,
        caret,
        live,
        only,
    } = view
    else {
        return;
    };
    let fld = field(*live, only.as_deref());
    let f = &fld.face;
    let (x, cy) = (p.x0 + fld.x, p.y0 + 26.0);
    if text.is_empty() {
        p.cv.text(f, &f.fit(empty, fld.w), x, mid(f, cy), WHITE, 0.42);
    }
    let caret = caret.kept_in(text);
    let seen = fld.seen(text, caret.at);
    let shown = &text[seen.clone()];
    let place = |i: usize| x + f.width(&text[seen.start..i.clamp(seen.start, seen.end)]);
    let sel = caret.selected();
    if !sel.is_empty() {
        let (a, b) = (place(sel.start), place(sel.end));
        p.cv.rrect(a - 1.0, cy - 11.0, b - a + 2.0, 22.0, 4.0, ICE, 0.32);
    }
    let (more_before, more_after) = (seen.start > 0, seen.end < text.len());
    p.cv.text_by(f, shown, x, mid(f, cy), &|gx| {
        let before = if more_before { (gx - x) / FADE } else { 1.0 };
        let after = if more_after {
            (x + fld.w - gx) / FADE
        } else {
            1.0
        };
        (WHITE, before.min(after).clamp(0.12, 1.0))
    });
    if *focused && *caret_on {
        p.cv.rrect(place(caret.at) + 0.5, cy - 9.0, 1.6, 18.0, 0.8, VOLT, 1.0);
    }
    p.hit(IslandHit::Input, (x - 4.0, p.y0 + 4.0, fld.w + 8.0, 44.0));

    let (chip_f, chip_x) = (CHIP(), p.x0 + fld.chip_x);
    let a = if p.hovers(IslandHit::Mode) { 1.0 } else { 0.85 };
    let ink = if *live { VOLT } else { AMBER };
    p.cv.rrect(chip_x, cy - 11.0, fld.chip_w, 22.0, 11.0, KEY_BG, a);
    p.cv.text(
        &chip_f,
        &fld.chip,
        chip_x + 8.0,
        mid(&chip_f, cy),
        ink,
        0.95,
    );
    p.hit(IslandHit::Mode, (chip_x, cy - 13.0, fld.chip_w, 26.0));

    let mic_x = p.x0 + fld.mic_x;
    let h = p.hovers(IslandHit::Mic);
    if h {
        p.cv.circle(mic_x, cy, 17.0, WHITE, 0.1);
    }
    icon_mic(p.cv, mic_x, cy, WHITE, if h { 1.0 } else { 0.62 });
    p.hit_round(IslandHit::Mic, mic_x, cy, 17.0);

    let send_x = p.x0 + fld.send_x;
    let ready = !text.trim().is_empty();
    let grow = if ready && p.hovers(IslandHit::Send) {
        1.5
    } else {
        0.0
    };
    let (bg, ink, a) = if ready {
        (VOLT, Rgb(0x0b, 0x0f, 0x17), 1.0)
    } else {
        (KEY_BG, WHITE, 0.4)
    };
    p.cv.circle(send_x, cy, 17.0 + grow, bg, 1.0);
    icon_up(p.cv, send_x, cy, ink, a);
    p.hit_round(IslandHit::Send, send_x, cy, 17.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn after(text: &str, edits: &[Edit]) -> (String, Caret) {
        let mut text = text.to_string();
        let mut c = Caret::end_of(&text);
        for e in edits {
            c.apply(&mut text, e);
        }
        (text, c)
    }

    #[test]
    fn typing_happens_at_the_caret() {
        let left = || Edit::Move(Step::WordLeft, false);
        let (t, c) = after("Open Notepad", &[left(), Edit::Insert("the ".into())]);
        assert_eq!((t.as_str(), c.at), ("Open the Notepad", 9));
        let (t, _) = after(
            "żółw",
            &[Edit::Move(Step::Left, false), Edit::Erase(Step::Left)],
        );
        assert_eq!(t, "żów");
        let (t, _) = after("one two", &[Edit::Erase(Step::WordLeft)]);
        assert_eq!(t, "one ");
        let (t, _) = after("one", &[Edit::Erase(Step::Right)]);
        assert_eq!(t, "one");
    }

    #[test]
    fn a_selection_is_replaced_and_left() {
        let (t, c) = after("Send it now", &[Edit::SelectAll, Edit::Insert("No".into())]);
        assert_eq!((t.as_str(), c), ("No", Caret::end_of("No")));
        let word = Edit::Move(Step::WordLeft, true);
        let (_, c) = after("Send it now", std::slice::from_ref(&word));
        assert_eq!(c.selected(), 8..11);
        let (_, c) = after("Send it now", &[word, Edit::Move(Step::Left, false)]);
        assert_eq!(c, Caret { at: 8, from: 8 });
    }

    #[test]
    fn a_caret_from_another_text_is_brought_back() {
        let mut text = "ąę".to_string();
        let mut c = Caret { at: 3, from: 90 };
        c.apply(&mut text, &Edit::Insert("x".into()));
        assert_eq!(text, "ąx");
    }

    #[test]
    fn a_click_finds_its_place_and_a_long_line_follows_the_caret() {
        let long = "Rename the screenshots on the desktop by date and put them in a folder";
        let view = |caret: Caret| IslandView::Type {
            text: long.into(),
            empty: String::new(),
            focused: true,
            caret_on: true,
            caret,
            live: false,
            only: None,
        };
        let start = view(Caret::default());
        assert_eq!(text_at(&start, 0.0), Some(0));
        let far = text_at(&start, 260.0).unwrap();
        assert!(far > 15 && far < long.len());
        assert_eq!(text_at(&view(Caret::end_of(long)), 999.0), Some(long.len()));
        let fld = field(false, None);
        for at in [0, 11, 40, long.len()] {
            let seen = fld.seen(long, at);
            assert!(seen.start <= at && at <= seen.end);
            assert!(fld.face.width(&long[seen]) <= fld.w + 1.0);
        }
    }
}
