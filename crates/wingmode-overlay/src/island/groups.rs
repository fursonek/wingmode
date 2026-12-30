//! What the island says while it is one line or a field: how to talk, what you are saying, the
//! step it is on, what you type.

use std::f32::consts::TAU;

use wingmode_theme::Rgb;

use super::canvas::{Cv, ease_out, mid};
use super::pieces::{
    Step, check_path, hint_width, icon_btn, icon_history, icon_keyboard, icon_settings, keycap,
    step_line,
};
use super::size::{
    LISTEN_MAX_LINES, STEPS_SHOWN, listen_height, listen_lines, who_face, who_label,
};
use super::{
    Caption, FlySteps, G_CAPTION, G_FLY, G_HINT, G_HOLD, G_LISTEN, G_NOTICE, G_RESULT, G_STEPS,
    G_TYPE, HitTarget, ICE, IslandHit, IslandSnapshot, IslandView, KEY_BG, ListenLabel, OK,
    Speaker, StepState, VOLT, WHITE,
};
use crate::text::{Face, wrap, wrap_words};

/// Where a group draws, and where it says what can be pressed.
pub(super) struct Pen<'a, 'c> {
    pub cv: &'a mut Cv<'c>,
    pub snap: &'a IslandSnapshot<'a>,
    pub hits: &'a mut Vec<HitTarget>,
    /// The island's top left corner.
    pub x0: f32,
    pub y0: f32,
}

impl Pen<'_, '_> {
    pub fn hovers(&self, id: IslandHit) -> bool {
        self.snap.hovered == Some(id)
    }

    pub fn hit(&mut self, id: IslandHit, (x, y, w, h): (f32, f32, f32, f32)) {
        self.hits.push(HitTarget {
            id,
            rect: (x + self.cv.ox, y + self.cv.oy, w, h),
        });
    }

    /// A round control around `(cx, cy)`.
    pub fn hit_round(&mut self, id: IslandHit, cx: f32, cy: f32, r: f32) {
        self.hit(id, (cx - r, cy - r, r * 2.0, r * 2.0));
    }

    /// Lines of words from `(x, y)`: the first `lit` are bright, the rest wait to be said.
    pub fn said(&mut self, f: &Face, lines: &[String], x: f32, mut y: f32, lit: usize) {
        let space = f.width(" ");
        let mut n = 0;
        for line in lines {
            let mut lx = x;
            for word in line.split(' ') {
                let a = if n < lit { 1.0 } else { 0.3 };
                lx += self.cv.text(f, word, lx, y, WHITE, a) + space;
                n += 1;
            }
            y += 23.0;
        }
    }
}

pub(super) fn draw(p: &mut Pen, view: &IslandView, group: u16) {
    match (group, view) {
        (G_HINT, IslandView::Hint { keys }) => hint(p, keys),
        (G_NOTICE, IslandView::Notice { text, .. }) => {
            let t = Face::sans(13.5);
            let (x, y) = (p.x0 + 46.0, mid(&t, p.y0 + 20.0));
            p.cv.text(&t, text, x, y, WHITE, 0.9);
        }
        (
            G_LISTEN,
            IslandView::Listen {
                said,
                tentative,
                label,
                ..
            },
        ) => listen(p, said, *tentative, *label),
        (
            G_FLY,
            IslandView::Fly {
                step,
                count,
                passthrough,
                ..
            },
        ) => fly(p, step, count, *passthrough),
        (
            G_CAPTION,
            IslandView::Fly {
                caption: Some(c), ..
            },
        ) => caption(p, c),
        (G_STEPS, IslandView::Fly { steps: s, .. }) => steps(p, s),
        (G_HOLD, IslandView::Hold { .. }) => super::cards::hold(p, view),
        (G_RESULT, IslandView::Result { .. }) => super::cards::result(p, view),
        (G_TYPE, IslandView::Type { .. }) => super::typing::draw(p, view),
        _ => {}
    }
}

fn hint(p: &mut Pen, keys: &str) {
    let t = Face::sans(13.5);
    let cy = p.y0 + 20.0;
    let mut x = p.x0 + 44.0;
    x += p.cv.text(&t, "Hold", x, mid(&t, cy), WHITE, 0.95) + 8.0;
    for part in keys.split('+') {
        x += keycap(p.cv, part.trim(), x, cy) + 4.0;
    }
    p.cv.text(&t, "and talk", x + 2.0, mid(&t, cy), WHITE, 0.5);
    let mut bx = p.x0 + hint_width(keys) - 6.0 - 15.0;
    type Icon = fn(&mut Cv, f32, f32, Rgb, f32);
    let icons: [(IslandHit, Icon); 3] = [
        (IslandHit::Settings, icon_settings),
        (IslandHit::History, icon_history),
        (IslandHit::Keyboard, icon_keyboard),
    ];
    for (id, icon) in icons {
        let h = p.hovers(id);
        icon_btn(p.cv, bx, cy, 15.0, h, KEY_BG, 1.0);
        icon(p.cv, bx, cy, WHITE, if h { 1.0 } else { 0.62 });
        p.hit_round(id, bx, cy, 15.0);
        bx -= 34.0;
    }
}

fn listen(p: &mut Pen, said: &str, tentative: usize, label: ListenLabel) {
    let f = Face::sans(16.5);
    let words: Vec<&str> = said.split_whitespace().collect();
    let lines = listen_lines(said);
    let shown = &lines[lines.len().saturating_sub(LISTEN_MAX_LINES)..];
    let mut y = p.y0 + 11.0 + 17.0;
    let x = p.x0 + 46.0;
    let thinking = matches!(label, ListenLabel::Planning | ListenLabel::Writing);
    if words.is_empty() {
        p.cv.text(&f, "Listening…", x, y, WHITE, 0.4);
    }
    let sure = words.len().saturating_sub(tentative);
    let sweep = (p.snap.time % 1.3) / 1.3 * 600.0 - 100.0;
    let space = f.width(" ");
    for line in shown {
        let mut lx = x;
        for &i in line {
            let age = p.snap.anim.word_ages.get(i).copied().unwrap_or(1.0);
            let e = ease_out(age / 0.45);
            let a = if i < sure { 1.0 } else { 0.5 };
            let y = y + (1.0 - e) * 6.0;
            lx += p.cv.text_by(&f, words[i], lx, y, &|gx| {
                if thinking {
                    let d = ((gx - x) - sweep).abs();
                    (WHITE, 0.42 + 0.58 * (1.0 - d / 70.0).max(0.0))
                } else {
                    (WHITE, a * e)
                }
            }) + space;
        }
        y += 23.0;
    }
    // The quiet line underneath: what is happening, and how to cancel.
    let f = Face::sans(12.5);
    let y = p.y0 + listen_height(said) - 12.0 - 6.5;
    let (text, c, a) = match label {
        ListenLabel::Listening => ("Listening until you stop talking", WHITE, 0.55),
        ListenLabel::Release => ("Let go to send", WHITE, 0.55),
        ListenLabel::Writing => ("Got it", VOLT, 0.95),
        ListenLabel::Starting => ("Starting in a moment", VOLT, 0.95),
        ListenLabel::Planning => ("Planning", WHITE, 0.55),
    };
    p.cv.text(&f, text, x, mid(&f, y), c, a);
    let esc = match label {
        ListenLabel::Planning => "Esc ×2 stops",
        _ => "Esc cancels",
    };
    let right = p.x0 + 440.0 - 18.0 - f.width(esc);
    p.cv.text(&f, esc, right, mid(&f, y), WHITE, 0.55);
}

fn fly(p: &mut Pen, step: &str, count: &str, passthrough: bool) {
    let a = p.snap.anim;
    let w = if a.expanded { 440.0 } else { 340.0 };
    let (x0, cy) = (p.x0, p.y0 + 23.0);
    let mono = Face::mono(11.5);
    let right = if passthrough { 62.0 } else { 46.0 };
    let count_w = mono.width(count);
    step_line(
        p.cv,
        &Face::bold(14.0),
        Step {
            now: step,
            before: a.step_prev.as_deref(),
            age: a.step_age,
        },
        (x0 + 44.0, cy),
        w - 44.0 - right - count_w - 12.0,
        p.snap.time,
    );
    let count_x = x0 + w - right - count_w - 2.0;
    p.cv.text(&mono, count, count_x, mid(&mono, cy), WHITE, 0.6);
    if passthrough {
        // Clicks go through while a live flight drives the mouse: say how to stop.
        let k = Face::bold(11.5);
        let label = "Esc ×2";
        let kw = k.width(label) + 14.0;
        let kx = x0 + w - 8.0 - kw;
        p.cv.rrect(kx, cy - 11.0, kw, 22.0, 11.0, KEY_BG, 1.0);
        p.cv.text(&k, label, kx + 7.0, mid(&k, cy), WHITE, 0.8);
    } else {
        let bx = x0 + w - 7.0 - 16.0;
        let h = p.hovers(IslandHit::Stop);
        let bg = if h { Rgb(0x2c, 0x2c, 0x2e) } else { KEY_BG };
        icon_btn(p.cv, bx, cy, 16.0, h, bg, 1.0);
        p.cv.rrect(bx - 5.0, cy - 5.0, 10.0, 10.0, 2.5, WHITE, 1.0);
        p.hit_round(IslandHit::Stop, bx, cy, 16.0);
    }
}

fn caption(p: &mut Pen, c: &Caption) {
    let you = c.who == Speaker::You;
    let lead = who_face();
    let x = p.x0 + 44.0;
    let y = p.y0 + 40.0 + 13.0;
    let who = if you { ICE } else { VOLT };
    let x = x + p.cv.text(&lead, who_label(c.who), x, y, who, 0.95) + 8.0;
    let f = Face::sans(14.0);
    let words: Vec<&str> = c.text.split_whitespace().collect();
    let lines = wrap_words(&f, &words, 340.0 - 18.0 - (x - p.x0));
    let lit = c.lit.unwrap_or(p.snap.anim.lit_clock);
    let space = f.width(" ");
    for (n, line) in lines.iter().take(2).enumerate() {
        let mut lx = x;
        for &i in line {
            let a = if you || i < lit { 0.92 } else { 0.3 };
            lx += p.cv.text(&f, words[i], lx, y + n as f32 * 20.0, WHITE, a) + space;
        }
    }
}

fn steps(p: &mut Pen, steps: &FlySteps) {
    let w = 440.0 - 36.0;
    let x = p.x0 + 18.0;
    let mut y = p.y0 + 46.0 + 4.0;
    p.cv.rrect(x, y, w, 1.0, 0.0, WHITE, 0.08);
    y += 10.0;
    let asked = Face::sans(12.5);
    for line in wrap(&asked, &format!("“{}”", steps.asked), w, 2) {
        p.cv.text(&asked, &line, x, y + 12.5, WHITE, 0.55);
        y += 17.5;
    }
    y += 12.0;
    let (plain, bold) = (Face::sans(13.5), Face::bold(13.5));
    let skip = steps.rows.len().saturating_sub(STEPS_SHOWN);
    for row in steps.rows.iter().skip(skip) {
        let (ix, iy) = (x + 8.0, y + 8.0);
        let (font, a) = match row.state {
            StepState::Done => {
                p.cv.circle(ix, iy, 8.0, OK, 1.0);
                if let Some(check) = check_path(ix, iy, 0.85, 1.0) {
                    p.cv.stroke(&check, Rgb(0x04, 0x14, 0x0c), 1.0, 1.8);
                }
                (&plain, 0.75)
            }
            StepState::Now => {
                p.cv.ring(ix, iy, 7.25, VOLT, 1.0, 1.5);
                let beat = 0.75 + 0.25 * (p.snap.time * TAU / 1.2).cos();
                p.cv.circle(ix, iy, 3.6 * beat, VOLT, 1.0);
                (&bold, 1.0)
            }
            StepState::Next => {
                p.cv.ring(ix, iy, 7.25, WHITE, 0.25, 1.5);
                (&plain, 0.45)
            }
        };
        let text = font.fit(&row.text, w - 26.0);
        p.cv.text(font, &text, x + 26.0, mid(font, iy), WHITE, a);
        y += 25.0;
    }
    if !steps.act.is_empty() {
        let f = Face::sans(12.5);
        let act = f.fit(&steps.act, w);
        p.cv.text(&f, &act, x, y + 3.0 + 11.5, ICE, 0.85);
    }
}
