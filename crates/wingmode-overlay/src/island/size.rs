//! How big the island is for what it says.

use super::pieces::hint_width;
use super::{Caption, FlySteps, IslandView, MAX_W, REST, Speaker};
use crate::text::{Face, wrap, wrap_text, wrap_words};

/// The mark's place in the resting island.
pub(super) const AT_REST: (f32, f32) = (6.0, 6.0);

/// Where the springs should go for a view: island width, height, and the left and top of the
/// mark. In the cards it lines up with the text under it.
pub fn island_target(view: &IslandView, expanded: bool) -> (f32, f32, (f32, f32)) {
    const LINE: (f32, f32) = (6.0, 9.0);
    const CARD: (f32, f32) = (18.0, 14.0);
    match view {
        IslandView::Idle => (REST, REST, AT_REST),
        IslandView::Hint { keys } => (hint_width(keys), REST, AT_REST),
        IslandView::Notice { text, .. } => {
            let w = (46.0 + Face::sans(13.5).width(text) + 18.0).clamp(160.0, MAX_W);
            (w, REST, AT_REST)
        }
        IslandView::Listen { said, .. } => (440.0, listen_height(said), LINE),
        IslandView::Fly { caption, steps, .. } => {
            if expanded {
                (440.0, 46.0 + steps_height(steps, 440.0), LINE)
            } else if let Some(c) = caption {
                (340.0, 46.0 + caption_height(c, 340.0) - 6.0, LINE)
            } else {
                (340.0, 46.0, LINE)
            }
        }
        IslandView::Hold { question, .. } => (440.0, hold_height(question), CARD),
        IslandView::Result {
            message,
            show_trace,
            trace,
            follow,
            ..
        } => (
            440.0,
            result_height(message, *show_trace, trace, follow.is_some()),
            CARD,
        ),
        IslandView::Type { .. } => (MAX_W, 52.0, (6.0, 12.0)),
    }
}

pub(super) fn listen_lines(said: &str) -> Vec<Vec<usize>> {
    let f = Face::sans(16.5);
    let words: Vec<&str> = said.split_whitespace().collect();
    wrap_words(&f, &words, 440.0 - 46.0 - 18.0)
}

pub(super) const LISTEN_MAX_LINES: usize = 4;

pub(super) fn listen_height(said: &str) -> f32 {
    let n = listen_lines(said).len().clamp(1, LISTEN_MAX_LINES) as f32;
    11.0 + n * 23.0 + 8.0 + 13.0 + 12.0
}

pub(super) fn caption_height(c: &Caption, w: f32) -> f32 {
    let f = Face::sans(14.0);
    let lead = who_face().width(who_label(c.who)) + 8.0;
    let words: Vec<&str> = c.text.split_whitespace().collect();
    let n = wrap_words(&f, &words, w - 44.0 - 18.0 - lead)
        .len()
        .clamp(1, 2) as f32;
    n * 20.0 + 14.0
}

pub(super) fn who_label(w: Speaker) -> &'static str {
    match w {
        Speaker::You => "You",
        Speaker::Wingmode => "Wingmode",
    }
}

pub(super) fn who_face() -> Face {
    Face::bold(14.0)
}

pub(super) const STEPS_SHOWN: usize = 6;

pub(super) fn steps_height(s: &FlySteps, w: f32) -> f32 {
    let asked = wrap(&Face::sans(12.5), &format!("“{}”", s.asked), w - 36.0, 2).len() as f32;
    let rows = s.rows.len().clamp(1, STEPS_SHOWN) as f32;
    let act = if s.act.is_empty() { 0.0 } else { 24.0 };
    4.0 + 10.0 + asked * 17.5 + 12.0 + rows * 16.0 + (rows - 1.0) * 9.0 + act + 16.0
}

pub(super) fn hold_lines(question: &str) -> Vec<String> {
    wrap(&Face::bold(17.5), question, 440.0 - 36.0, 3)
}

pub(super) fn hold_height(question: &str) -> f32 {
    14.0 + 28.0 + 8.0 + hold_lines(question).len().max(1) as f32 * 23.0 + 12.0 + 36.0 + 16.0
}

pub(super) const TRACE_MAX: usize = 8;

/// What a flight ended with, set: a few words large, a longer text small, to be read.
pub(super) struct Message {
    pub lines: Vec<String>,
    pub to_read: bool,
    /// There is more of it than the card holds.
    pub cut: bool,
}

impl Message {
    const LARGE_LINES: usize = 5;
    const READ_LINES: usize = 13;
    /// More never fits, so it is not even measured.
    const READ_CHARS: usize = 1600;
    /// How tall an empty line is.
    const GAP: f32 = 9.0;

    pub fn set(text: &str) -> Self {
        let room = 440.0 - 36.0;
        let end = text.char_indices().nth(Self::READ_CHARS);
        let start = &text[..end.map_or(text.len(), |(at, _)| at)];
        let large = wrap(&Face::bold(17.5), start, room, Self::LARGE_LINES + 1);
        // Paragraphs make it a text, however short.
        let text = start.trim().contains("\n\n");
        if large.len() <= Self::LARGE_LINES && !text {
            return Self {
                lines: large,
                to_read: false,
                cut: false,
            };
        }
        let f = Self::reading();
        let mut lines = wrap_text(&f, start, room);
        let cut = end.is_some() || lines.len() > Self::READ_LINES;
        if cut {
            lines.truncate(Self::READ_LINES);
            while lines.last().is_some_and(String::is_empty) {
                lines.pop();
            }
            if let Some(last) = lines.last_mut() {
                *last = f.fit(&format!("{last} …"), room);
            }
        }
        Self {
            lines,
            to_read: true,
            cut,
        }
    }

    pub fn reading() -> Face {
        Face::sans(14.5)
    }

    /// From one line of it to the next.
    pub fn step(&self, line: &str) -> f32 {
        match (self.to_read, line.is_empty()) {
            (false, _) => 23.0,
            (true, false) => 20.0,
            (true, true) => Self::GAP,
        }
    }

    pub fn height(&self) -> f32 {
        self.lines
            .iter()
            .map(|l| self.step(l))
            .sum::<f32>()
            .max(23.0)
    }
}

pub(super) fn result_height(
    message: &str,
    show_trace: bool,
    trace: &[String],
    follow: bool,
) -> f32 {
    let mut h = 14.0 + 28.0 + 8.0 + Message::set(message).height();
    if show_trace && !trace.is_empty() {
        h += 12.0 + 20.0 + trace.len().min(TRACE_MAX) as f32 * 20.0;
    }
    h += 12.0 + 32.0;
    if follow {
        h += 12.0 + 18.0;
    }
    h + 16.0
}
