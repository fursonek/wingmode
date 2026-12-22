//! The two cards: the question before something that cannot be taken back, and the result.

use wingmode_theme::Rgb;

use super::canvas::{mid, rrect};
use super::groups::Pen;
use super::pieces::{Btn, button, button_width, icon_x, wave};
use super::size::{Message, TRACE_MAX, hold_height, hold_lines, result_height};
use super::{AMBER, FollowUp, IslandHit, IslandView, KEY_BG, RED, WHITE};
use crate::text::Face;

/// Both cards are this wide; what is in them starts `EDGE` in.
const W: f32 = 440.0;
const EDGE: f32 = 18.0;
/// The first baseline of the question or the message.
const TEXT_Y: f32 = 14.0 + 28.0 + 8.0 + 17.0;

/// The first line, next to the mark: a lead, then what else there is to know, in small.
fn head(p: &mut Pen, text: &str, color: Rgb, meta: &str, right: f32) {
    let lead = &Face::bold(14.0);
    let (x, cy) = (p.x0 + EDGE + 38.0, p.y0 + 28.0);
    let end = x + p.cv.text(lead, text, x, mid(lead, cy), color, 1.0) + 9.0;
    let f = Face::sans(13.0);
    let meta = f.fit(meta, p.x0 + W - EDGE - right - end);
    p.cv.text(&f, &meta, end, mid(&f, cy), WHITE, 0.62);
}

pub(super) fn hold(p: &mut Pen, view: &IslandView) {
    let IslandView::Hold {
        kicker,
        meta,
        question,
        lit,
        verb,
        danger,
        settled,
        reply,
        listening,
        level,
        hint,
        countdown,
        ..
    } = view
    else {
        return;
    };
    let x = p.x0 + EDGE;
    let accent = if *danger { RED } else { AMBER };
    head(p, kicker, accent, meta, 0.0);
    let lit = lit.unwrap_or(p.snap.anim.lit_clock);
    let lines = hold_lines(question);
    p.said(&Face::bold(17.5), &lines, x, p.y0 + TEXT_Y, lit);

    // The answer row: what you said back, then the buttons.
    let bottom = p.y0 + hold_height(question);
    let y = bottom - 16.0 - 36.0;
    let cy = y + 18.0;
    let field_w = W - EDGE * 2.0 - button_width(verb) - button_width("Not now") - 16.0;
    // The field is for what you say; without that, only a line of help sits there.
    let talking = *listening || !reply.is_empty();
    let mut fx = x;
    if talking {
        p.cv.rrect(x, y, field_w, 36.0, 18.0, Rgb(0x14, 0x14, 0x16), 1.0);
        if let Some(edge) = rrect(x + 0.5, y + 0.5, field_w - 1.0, 35.0, 17.5) {
            p.cv.stroke(&edge, accent, 0.12 + level * 0.6, 1.0);
        }
        fx += 14.0;
    }
    if *listening {
        fx += wave(p.cv, fx, cy, 5, 18.0, *level, p.snap.time, accent, 0.95) + 10.0;
    }
    let f = Face::sans(if talking { 15.0 } else { 13.5 });
    let (text, a) = if reply.is_empty() {
        (hint, 0.5)
    } else {
        (reply, 1.0)
    };
    let text = f.fit(text, x + field_w - 12.0 - fx);
    p.cv.text(&f, &text, fx, mid(&f, cy), WHITE, a);

    let kind = if *danger { Btn::Danger } else { Btn::Primary };
    let (mut bx, by) = (x + field_w + 8.0, y + 2.0);
    bx += button(p, IslandHit::Approve, verb, bx, by, kind, !*settled) + 4.0;
    button(p, IslandHit::Cancel, "Not now", bx, by, Btn::Ghost, false);

    // Time left to answer drains along the bottom edge.
    let left = W * countdown.clamp(0.0, 1.0);
    p.cv.rrect(p.x0, bottom - 2.0, left, 2.0, 1.0, accent, 0.9);
}

pub(super) fn result(p: &mut Pen, view: &IslandView) {
    let IslandView::Result {
        lead,
        meta,
        message,
        lit,
        primary,
        show_trace,
        trace,
        copied,
        follow,
        ..
    } = view
    else {
        return;
    };
    let x = p.x0 + EDGE;
    head(p, lead, WHITE, meta, 34.0);
    let (cx, cy) = (p.x0 + W - EDGE - 8.0, p.y0 + 28.0);
    let h = p.hovers(IslandHit::Dismiss);
    if h {
        p.cv.circle(cx, cy, 14.0, WHITE, 0.1);
    }
    icon_x(p.cv, cx, cy, WHITE, if h { 1.0 } else { 0.5 });
    p.hit_round(IslandHit::Dismiss, cx, cy, 14.0);

    let words = Message::set(message);
    if words.to_read {
        let f = Message::reading();
        let mut ty = p.y0 + TEXT_Y - 3.0;
        for line in &words.lines {
            p.cv.text(&f, line, x, ty, WHITE, 0.9);
            ty += words.step(line);
        }
    } else {
        let lit = lit.unwrap_or(p.snap.anim.lit_clock);
        p.said(&Face::bold(17.5), &words.lines, x, p.y0 + TEXT_Y, lit);
    }
    let mut y = p.y0 + TEXT_Y - 17.0 + words.height();

    if *show_trace && !trace.is_empty() {
        y += 12.0;
        let shown = &trace[trace.len().saturating_sub(TRACE_MAX)..];
        let h = 20.0 + shown.len() as f32 * 20.0;
        let w = W - EDGE * 2.0;
        p.cv.rrect(x, y, w, h, 14.0, KEY_BG, 1.0);
        let f = Face::sans(13.0);
        for (i, line) in shown.iter().enumerate() {
            let line = f.fit(line, w - 24.0);
            let ty = y + 24.0 + i as f32 * 20.0;
            p.cv.text(&f, &line, x + 12.0, ty, WHITE, 0.8);
        }
        y += h;
    }

    y += 12.0;
    let mut bx = x;
    if let Some(label) = primary {
        bx += button(p, IslandHit::Primary, label, bx, y, Btn::Primary, false) + 8.0;
    }
    if words.cut {
        bx += button(p, IslandHit::Read, "Read all", bx, y, Btn::Soft, false) + 8.0;
    }
    if !trace.is_empty() {
        let label = if *show_trace { "Hide steps" } else { "Steps" };
        bx += button(p, IslandHit::Steps, label, bx, y, Btn::Soft, false) + 8.0;
    }
    let label = if *copied { "Copied" } else { "Copy" };
    button(p, IslandHit::Copy, label, bx, y, Btn::Ghost, false);

    if let Some(more) = follow {
        let bottom = p.y0 + result_height(message, *show_trace, trace, true);
        follow_up(p, more, y + 32.0 + 12.0 + 9.0, bottom);
    }
}

/// It still listens for a moment; the line along the bottom says for how long.
fn follow_up(p: &mut Pen, more: &FollowUp, cy: f32, bottom: f32) {
    let x = p.x0 + EDGE;
    let level = if more.listening { more.level } else { 0.08 };
    let end = x + wave(p.cv, x, cy, 4, 16.0, level, p.snap.time, WHITE, 0.75) + 10.0;
    let f = Face::sans(13.0);
    let ask = "Anything else? Just say it.";
    p.cv.text(&f, ask, end, mid(&f, cy), WHITE, 0.55);
    let f = Face::sans(11.5);
    let keys = format!("or {}", more.keys);
    let right = p.x0 + W - EDGE - f.width(&keys);
    p.cv.text(&f, &keys, right, mid(&f, cy), WHITE, 0.38);
    let left = (W - 48.0) * p.snap.anim.follow_left.clamp(0.0, 1.0);
    p.cv.rrect(p.x0 + 24.0, bottom - 2.0, left, 2.0, 1.0, WHITE, 0.35);
}
