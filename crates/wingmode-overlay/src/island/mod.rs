//! The Island: one black shape at the top of the screen that is all of Wingmode's floating UI.
//!
//! It listens (the words appear as you speak), works (a live ring, a step that slides in, a
//! light along its edge), asks (a card with the question it also says out loud) and answers
//! (the result, then a moment open for a follow-up). Pure `tiny-skia`: this module
//! draws one frame from an [`IslandSnapshot`]; the window thread in `aero_win` owns the
//! springs and clocks that animate it.

mod canvas;
mod cards;
mod groups;
mod mark;
mod motion;
mod pieces;
mod size;
#[cfg(test)]
mod tests;
pub mod typing;

use tiny_skia::{
    FillRule, GradientStop, LinearGradient, Mask, Paint, Pixmap, Point, SpreadMode, Transform,
};
use wingmode_theme::Rgb;
use wingmode_theme::night::{AMBER, ICE, OK, VOLT};

use self::canvas::{Cv, col, rrect};
pub use self::motion::Motion;
pub use self::size::island_target;
pub use self::typing::Caret;

/// Room around the island inside the canvas for its shadow and glow (logical px).
pub const PAD_X: f32 = 30.0;
pub const PAD_TOP: f32 = 12.0;
pub const PAD_BOTTOM: f32 = 40.0;
/// The widest the island gets; the canvas is always this wide, so the window never moves.
pub const MAX_W: f32 = 460.0;
/// Seconds from one breath of the resting mark to the next.
pub const REST_BREATH: f32 = 3.4;
/// The resting island: just the mark.
pub const REST: f32 = 40.0;

const RED: Rgb = Rgb(0xff, 0x70, 0x66);
const WHITE: Rgb = Rgb(255, 255, 255);
const KEY_BG: Rgb = Rgb(0x1c, 0x1c, 0x1e);

/// Something on the island that can be pressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IslandHit {
    /// The mark: press and hold to talk, tap to talk hands-free.
    Glyph,
    /// Anywhere else on the island.
    Body,
    Keyboard,
    History,
    Settings,
    Stop,
    Approve,
    Cancel,
    Primary,
    Steps,
    Copy,
    /// The rest of an answer that is too long for the card.
    Read,
    Dismiss,
    Input,
    Mic,
    Send,
    /// Live / preview switch in the typing field.
    Mode,
}

#[derive(Debug, Clone, Copy)]
pub struct HitTarget {
    pub id: IslandHit,
    /// Logical rect `(x, y, w, h)` relative to the canvas top-left.
    pub rect: (f32, f32, f32, f32),
}

impl HitTarget {
    pub fn contains(&self, lx: f32, ly: f32) -> bool {
        let (x, y, w, h) = self.rect;
        lx >= x && lx <= x + w && ly >= y && ly <= y + h
    }
}

/// The accent a state takes: the mark, its ring and its glow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Volt,
    Ice,
    Amber,
    Ok,
    Red,
}

impl Tone {
    fn rgb(self) -> Rgb {
        match self {
            Tone::Volt => VOLT,
            Tone::Ice => ICE,
            Tone::Amber => AMBER,
            Tone::Ok => OK,
            Tone::Red => RED,
        }
    }
}

/// How a finished flight went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResultTone {
    Ok,
    /// Stopped, cancelled, taken over, stuck or out of steps: not a failure, not done.
    Stopped,
    Error,
    Preview,
}

/// The small line under what you are saying.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListenLabel {
    /// Hands-free: it ends when you stop talking.
    Listening,
    /// Push to talk: you are holding the key.
    Release,
    /// The words are being written down.
    Writing,
    /// The words fly in a moment, unless they are cancelled.
    Starting,
    /// The model is planning the first step.
    Planning,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepState {
    Done,
    Now,
    Next,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StepRow {
    pub text: String,
    pub state: StepState,
}

/// The flight's plan so far, shown when you hover the island while it works.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FlySteps {
    /// What you asked for.
    pub asked: String,
    pub rows: Vec<StepRow>,
    /// The latest action, as the model wrote it.
    pub act: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Speaker {
    You,
    Wingmode,
}

/// A line spoken while flying: Wingmode's words, or yours ("stop").
#[derive(Debug, Clone, PartialEq)]
pub struct Caption {
    pub who: Speaker,
    pub text: String,
    /// Words already spoken, from the speech engine. `None` lights them by the clock.
    pub lit: Option<usize>,
}

/// The moment after a result when Wingmode still listens for a follow-up.
#[derive(Debug, Clone, PartialEq)]
pub struct FollowUp {
    pub listening: bool,
    pub level: f32,
    /// How long it stays open, in seconds (the drain under the card).
    pub secs: f32,
    /// The shortcut that talks, for the person: `Ctrl+Space`.
    pub keys: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum IslandView {
    /// Only the mark.
    Idle,
    /// Hovered: how to talk, and the way to type, the history and the settings.
    Hint { keys: String },
    /// A short note: "Nothing heard", "The voice model is loading".
    Notice { text: String, tone: Tone },
    /// You are talking (or it is planning what you said).
    Listen {
        said: String,
        /// Trailing words still a guess (lighter until confirmed).
        tentative: usize,
        label: ListenLabel,
        level: f32,
    },
    /// A flight is under way.
    Fly {
        step: String,
        /// "3 · 12s".
        count: String,
        /// Actions so far: each new one is a tap on the mark.
        actions: u32,
        /// 0..1, how far along (it eases toward the end, it never knows the total).
        progress: f32,
        caption: Option<Caption>,
        steps: FlySteps,
        /// The window lets clicks through while a live flight drives the mouse: Esc twice stops.
        passthrough: bool,
        speaking: bool,
    },
    /// Waiting for your OK.
    Hold {
        kicker: String,
        meta: String,
        question: String,
        lit: Option<usize>,
        verb: String,
        danger: bool,
        settled: bool,
        /// What you said back.
        reply: String,
        listening: bool,
        level: f32,
        /// The quiet line in the answer field ("Say “no” to skip").
        hint: String,
        /// 1..0 time left.
        countdown: f32,
        speaking: bool,
    },
    /// A finished flight.
    Result {
        tone: ResultTone,
        lead: String,
        meta: String,
        message: String,
        lit: Option<usize>,
        primary: Option<String>,
        show_trace: bool,
        trace: Vec<String>,
        copied: bool,
        follow: Option<FollowUp>,
        speaking: bool,
    },
    /// Typing instead of talking.
    Type {
        text: String,
        /// What the empty line says.
        empty: String,
        focused: bool,
        /// The blinking caret shows now.
        caret_on: bool,
        caret: Caret,
        live: bool,
        /// Flights stay in this app.
        only: Option<String>,
    },
}

impl IslandView {
    /// The mark's colour.
    pub fn tone(&self) -> Tone {
        match self {
            IslandView::Listen { .. } => Tone::Ice,
            IslandView::Hold { danger, .. } => {
                if *danger {
                    Tone::Red
                } else {
                    Tone::Amber
                }
            }
            IslandView::Result { tone, .. } => match tone {
                ResultTone::Ok => Tone::Ok,
                ResultTone::Stopped | ResultTone::Preview => Tone::Amber,
                ResultTone::Error => Tone::Red,
            },
            IslandView::Notice { tone, .. } => *tone,
            _ => Tone::Volt,
        }
    }

    /// Which content groups the view shows; a group fades in when it first appears.
    pub fn groups(&self, expanded: bool) -> u16 {
        match self {
            IslandView::Idle => 0,
            IslandView::Hint { .. } => G_HINT,
            IslandView::Notice { .. } => G_NOTICE,
            IslandView::Listen { .. } => G_LISTEN,
            IslandView::Fly { caption, .. } => {
                G_FLY
                    | if expanded {
                        G_STEPS
                    } else if caption.is_some() {
                        G_CAPTION
                    } else {
                        0
                    }
            }
            IslandView::Hold { .. } => G_HOLD,
            IslandView::Result { .. } => G_RESULT,
            IslandView::Type { .. } => G_TYPE,
        }
    }

    /// Something keeps moving (so the window keeps its fast frame clock).
    pub fn lively(&self) -> bool {
        match self {
            IslandView::Listen { .. } | IslandView::Fly { .. } => true,
            IslandView::Hold {
                listening,
                speaking,
                ..
            } => *listening || *speaking,
            IslandView::Result {
                follow, speaking, ..
            } => *speaking || follow.is_some(),
            _ => false,
        }
    }
}

pub const G_HINT: u16 = 1;
pub const G_NOTICE: u16 = 1 << 1;
pub const G_LISTEN: u16 = 1 << 2;
pub const G_FLY: u16 = 1 << 3;
pub const G_CAPTION: u16 = 1 << 4;
pub const G_STEPS: u16 = 1 << 5;
pub const G_HOLD: u16 = 1 << 6;
pub const G_RESULT: u16 = 1 << 7;
pub const G_TYPE: u16 = 1 << 8;
/// How many content groups there are (`G_*` bits).
pub const ALL_GROUP_COUNT: usize = 9;
const ALL_GROUPS: [u16; ALL_GROUP_COUNT] = [
    G_HINT, G_NOTICE, G_LISTEN, G_FLY, G_CAPTION, G_STEPS, G_HOLD, G_RESULT, G_TYPE,
];

/// What the window thread animates and hands to [`render_island`] for one frame.
#[derive(Debug, Clone, Default)]
pub struct IslandAnim {
    /// Current island size, and the left and top of the mark, from springs.
    pub w: f32,
    pub h: f32,
    pub mark: (f32, f32),
    /// Smoothed voice level (yours or Wingmode's), 0..1.
    pub level: f32,
    /// Eased progress ring.
    pub progress: f32,
    /// Seconds since the last action (the tap on the mark), if recent.
    pub tap_age: Option<f32>,
    /// The step that is leaving, and how long since the new one arrived.
    pub step_prev: Option<String>,
    pub step_age: f32,
    /// Seconds each word of the transcript has been on screen (same order as the words).
    pub word_ages: Vec<f32>,
    /// Words lit by the clock (when the view gives no `lit`).
    pub lit_clock: usize,
    /// 1..0 left of the follow-up window.
    pub follow_left: f32,
    /// Seconds since the result appeared (the check mark draws itself).
    pub result_age: f32,
    /// Alpha of each content group (bit index of `G_*`).
    pub group_alpha: [f32; ALL_GROUP_COUNT],
    /// Hovering long enough to open the steps.
    pub expanded: bool,
}

pub struct IslandSnapshot<'a> {
    pub view: &'a IslandView,
    /// The view that is fading out, and its alpha: only its groups the new view lacks.
    pub ghost: Option<(&'a IslandView, f32)>,
    pub anim: &'a IslandAnim,
    pub scale: f32,
    pub time: f32,
    pub hovered: Option<IslandHit>,
    pub animate: bool,
}

pub struct IslandFrame {
    pub pixmap: Pixmap,
    pub width_l: f32,
    pub height_l: f32,
    /// Logical x of the island's centre in the canvas (the anchor).
    pub center_x_l: f32,
    /// Logical y of the island's top edge in the canvas.
    pub top_l: f32,
    pub hits: Vec<HitTarget>,
}

pub fn render_island(snap: &IslandSnapshot) -> Option<IslandFrame> {
    let s = snap.scale.max(0.5);
    let a = snap.anim;
    let (w, h) = (a.w.max(REST * 0.6), a.h.max(REST * 0.6));
    let target = island_target(snap.view, a.expanded);
    // The canvas grows in steps, so the window is not resized every frame of a morph.
    let tall = h.max(target.1);
    let canvas_h = PAD_TOP + ((tall + 8.0) / 48.0).ceil() * 48.0 + PAD_BOTTOM;
    let width_l = MAX_W + PAD_X * 2.0;
    let mut pm = Pixmap::new((width_l * s).ceil() as u32, (canvas_h * s).ceil() as u32)?;
    let cx = width_l / 2.0;
    let x0 = cx - w / 2.0;
    let y0 = PAD_TOP;
    let r = (h / 2.0).min(28.0);
    let tone = snap.view.tone();
    let c = tone.rgb();
    let mut hits = Vec::new();

    // Shadow and, while listening, a glow that breathes with your voice.
    {
        let mut cv = Cv {
            pm: &mut pm,
            s,
            ox: 0.0,
            oy: 0.0,
            alpha: 1.0,
            clip: None,
        };
        let black = Rgb(0, 0, 0);
        cv.halo((x0, y0 + 8.0, w, h), r, 24.0, black, 0.3);
        cv.halo((x0, y0 + 1.0, w, h), r, 5.0, black, 0.16);
        let listening = matches!(snap.view, IslandView::Listen { .. });
        if listening {
            let reach = 8.0 + a.level * 20.0;
            cv.halo((x0, y0, w, h), r, reach, ICE, 0.12 + a.level * 0.34);
        }
    }

    // The island itself.
    let body = rrect(x0, y0, w, h, r)?;
    {
        let mut cv = Cv {
            pm: &mut pm,
            s,
            ox: 0.0,
            oy: 0.0,
            alpha: 1.0,
            clip: None,
        };
        cv.fill(&body, Rgb(0, 0, 0), 1.0);
        if let Some(rim) = rrect(x0 + 0.25, y0 + 0.25, w - 0.5, h - 0.5, r - 0.25) {
            let rim_a = if snap.hovered.is_some() && matches!(snap.view, IslandView::Idle) {
                0.3
            } else {
                0.15
            };
            cv.stroke(&rim, WHITE, rim_a, 0.5);
        }
    }
    hits.push(HitTarget {
        id: IslandHit::Body,
        rect: (x0, y0, w, h),
    });

    let mut clip = Mask::new(pm.width(), pm.height())?;
    clip.fill_path(&body, FillRule::Winding, true, Transform::from_scale(s, s));

    // A light runs along the lower edge while it works or plans.
    let working = matches!(snap.view, IslandView::Fly { .. })
        || matches!(
            snap.view,
            IslandView::Listen {
                label: ListenLabel::Planning | ListenLabel::Writing,
                ..
            }
        );
    if working && snap.animate {
        let t = (snap.time % 2.2) / 2.2;
        let t = t * t * (3.0 - 2.0 * t);
        let seg = w * 0.35;
        let sx = x0 - seg + t * (w + seg);
        let lit = Rgb(
            ((u16::from(c.0) + 255) / 2) as u8,
            ((u16::from(c.1) + 255) / 2) as u8,
            ((u16::from(c.2) + 255) / 2) as u8,
        );
        let stops = vec![
            GradientStop::new(0.0, col(lit, 0.0)),
            GradientStop::new(0.5, col(lit, 0.85)),
            GradientStop::new(1.0, col(lit, 0.0)),
        ];
        if let Some(shader) = LinearGradient::new(
            Point::from_xy(sx, 0.0),
            Point::from_xy(sx + seg, 0.0),
            stops,
            SpreadMode::Pad,
            Transform::identity(),
        ) {
            let p = Paint {
                shader,
                anti_alias: true,
                ..Paint::default()
            };
            if let Some(line) = rrect(x0, y0 + h - 1.6, w, 1.6, 0.8) {
                pm.fill_path(
                    &line,
                    &p,
                    FillRule::Winding,
                    Transform::from_scale(s, s),
                    Some(&clip),
                );
            }
        }
    }

    // Content groups: the view's own, then the leaving view's that the new one lacks.
    let now_groups = snap.view.groups(a.expanded);
    {
        let mut cv = Cv {
            pm: &mut pm,
            s,
            ox: 0.0,
            oy: 0.0,
            alpha: 1.0,
            clip: Some(&clip),
        };
        if let Some((ghost, ga)) = snap.ghost {
            let gg = ghost.groups(false) & !now_groups;
            if gg != 0 && ga > 0.01 {
                let mut sink = Vec::new();
                draw_groups(&mut cv, snap, ghost, gg, |_| ga, (x0, y0), &mut sink);
            }
        }
        draw_groups(
            &mut cv,
            snap,
            snap.view,
            now_groups,
            |g| a.group_alpha[g.trailing_zeros() as usize],
            (x0, y0),
            &mut hits,
        );
    }

    // The mark sits on top of everything.
    let at = (x0 + a.mark.0 + 14.0, y0 + a.mark.1 + 14.0);
    mark::draw(&mut pm, s, snap, at, c, &mut hits);

    Some(IslandFrame {
        pixmap: pm,
        width_l,
        height_l: canvas_h,
        center_x_l: cx,
        top_l: y0,
        hits,
    })
}

fn draw_groups(
    cv: &mut Cv,
    snap: &IslandSnapshot,
    view: &IslandView,
    groups: u16,
    alpha_of: impl Fn(u16) -> f32,
    (x0, y0): (f32, f32),
    hits: &mut Vec<HitTarget>,
) {
    for g in ALL_GROUPS.into_iter().filter(|g| groups & g != 0) {
        let a = alpha_of(g).clamp(0.0, 1.0);
        if a <= 0.01 {
            continue;
        }
        // Entering content rises a few pixels as it fades in.
        cv.alpha = a;
        cv.oy = (1.0 - a) * 5.0;
        let before = hits.len();
        let mut pen = groups::Pen {
            cv,
            snap,
            hits,
            x0,
            y0,
        };
        groups::draw(&mut pen, view, g);
        // Half-faded controls cannot be pressed yet.
        if a <= 0.6 {
            hits.truncate(before);
        }
    }
    cv.alpha = 1.0;
    cv.oy = 0.0;
}
