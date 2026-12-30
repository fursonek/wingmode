//! The Island: one black shape at the top of the screen that listens, takes a typed task, shows
//! the flight, asks at a hold and answers. Its window and animation live in
//! `wingmode_overlay::aero_win`; this file decides what it shows and what its presses do.

use std::time::{Duration, Instant};

use wingmode_core::{RiskClass, escape_untrusted_text};
use wingmode_overlay::{
    AeroEvent, AeroState, Caption, FlySteps, FollowUp, IslandHit, IslandView, ListenLabel,
    ResultTone, Speaker, StepRow, StepState, Tone,
};
use wingmode_voice::model;

use super::WingmodeApp;
use super::settings::Tab;
use super::voice::{FOLLOW_SECS, Purpose, says_yes};
use crate::flight::{HOLD_TIMEOUT, HoldAnswer};
use crate::model::{Fix, aloud};
use crate::widgets::reduced;
use crate::win;

/// A finished flight's card leaves on its own if nobody uses it: soon after a success, later
/// after a problem (there may be something to read or fix).
const RESULT_LINGER_OK: f64 = 15.0;
const RESULT_LINGER_PROBLEM: f64 = 45.0;
/// ... and it stays longer the more there is to read: this much for each character.
const READ_SECS: f64 = 0.08;
/// A hold's Approve ignores presses this soon after it appears (stray clicks, clickjacking).
const HOLD_SETTLE: Duration = Duration::from_millis(400);
/// How long a line said during a flight stays under the step.
const CAPTION_SECS: f64 = 6.0;
const REPLY_SECS: f64 = 3.5;
/// Between the top of the screen and the Island: clear of browser tabs and title bars.
const FROM_TOP: f32 = 47.0;

/// What Wingmode last said out loud, so each hold and each result is said once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Spoken {
    Hold(Instant),
    Result(Option<Instant>),
}

/// A few words on the Island, until this time (egui time).
pub(super) struct Notice {
    pub text: String,
    tone: Tone,
    until: f64,
}

struct ResultParts {
    tone: ResultTone,
    lead: &'static str,
    meta: String,
    message: String,
    primary: Option<String>,
}

impl WingmodeApp {
    pub(super) fn notify(&mut self, tone: Tone, text: impl Into<String>, until: f64) {
        self.notice = Some(Notice {
            text: text.into(),
            tone,
            until,
        });
    }

    pub(super) fn notice(&self, now: f64) -> Option<&Notice> {
        self.notice.as_ref().filter(|n| now < n.until)
    }

    /// A flight has ended and its result sits on the island.
    pub(super) fn showing_result(&self) -> bool {
        self.card && !self.flying() && self.hold.is_none() && self.log.ending.is_some()
    }

    /// Closes the result.
    pub(super) fn dismiss_result(&mut self) {
        self.card = false;
        self.show_trace = false;
        if matches!(self.spoken, Some(Spoken::Result(_))) {
            self.speech.stop();
        }
        if self.voice.listening() && self.voice.purpose == Purpose::Follow {
            self.cancel_listening();
        }
        self.listen_after = None;
    }

    fn result_parts(&self) -> Option<ResultParts> {
        let end = self.log.ending.as_ref()?;
        let (tone, lead) = if end.bad {
            (ResultTone::Error, "Couldn't finish")
        } else {
            match &end.fix {
                None => (ResultTone::Ok, "Done"),
                Some(Fix::RunLive) => (ResultTone::Preview, "Preview"),
                Some(_) if end.text.starts_with("You have control") => {
                    (ResultTone::Stopped, "You took over")
                }
                Some(_) if end.text.starts_with("Cancelled") => (ResultTone::Stopped, "Cancelled"),
                Some(_) => (ResultTone::Stopped, "Stopped"),
            }
        };
        // The model's own words are the answer people wait for ("Saved the list in Notepad", or
        // the text they asked for); "Done in 4 steps" is bookkeeping.
        let answer = self.log.answer.as_str();
        let message = if tone == ResultTone::Ok && !answer.is_empty() {
            answer.to_string()
        } else {
            let why = self.log.why.as_deref().unwrap_or_default();
            [end.text.as_str(), why, answer]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("\n")
        };
        let mut meta = Vec::new();
        match self.log.step {
            0 => {}
            1 => meta.push("1 step".to_string()),
            n => meta.push(format!("{n} steps")),
        }
        if let Some(t) = self.log.seconds() {
            meta.push(format!("{t:.1}s"));
        }
        meta.extend(self.log.cost());
        Some(ResultParts {
            tone,
            lead,
            meta: meta.join(" · "),
            message,
            primary: end.fix.map(|f| match f {
                Fix::RunLive => "Run it".into(),
                Fix::OpenSettings => "Open settings".into(),
                Fix::TryAgain => "Try again".into(),
            }),
        })
    }

    fn trace_lines(&self) -> Vec<String> {
        let mut lines: Vec<String> = self.log.loose.iter().map(|a| a.text.clone()).collect();
        for w in &self.log.waypoints {
            lines.extend(w.actions.iter().map(|a| a.text.clone()));
        }
        lines
    }

    /// What was pressed and typed on the Island.
    pub(super) fn island_events(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        while let Some(ev) = self.island.try_recv() {
            match ev {
                AeroEvent::TalkDown => self.talk_down(ctx),
                AeroEvent::TalkUp => self.talk_up(ctx, None),
                AeroEvent::Edit(edit) => self.edit_task(&edit, now),
                AeroEvent::Copy(cut) => self.copy_task(ctx, cut, now),
                AeroEvent::Submit => {
                    if let Some(h) = &self.hold {
                        // A real key press: the input hooks saw it, so it can approve.
                        if h.shown.elapsed() >= HOLD_SETTLE {
                            self.answer(HoldAnswer::Approve);
                        }
                    } else if self.voice.listening() {
                        self.toggle_voice(ctx);
                    } else if self.idle_mode() && !self.task.trim().is_empty() {
                        self.typing = false;
                        self.next_from_voice = false;
                        self.start(ctx);
                    }
                }
                AeroEvent::Escape => self.escape(),
                AeroEvent::HistoryUp => self.recall_task(true),
                AeroEvent::HistoryDown => self.recall_task(false),
                AeroEvent::ToggleMic => {
                    self.typing = false;
                    self.toggle_voice(ctx);
                }
                AeroEvent::FocusChanged(focused) => {
                    self.island_keys = focused;
                    if !focused && self.typing && self.task.trim().is_empty() {
                        self.typing = false;
                    }
                }
                AeroEvent::HoverState(h) => self.hovered = h,
                AeroEvent::Click(hit) => self.island_click(ctx, hit, now),
            }
        }
    }

    fn escape(&mut self) {
        if self.hold.is_some() {
            self.answer(HoldAnswer::Cancel);
        } else if self.voice.busy() {
            self.cancel_listening();
        } else if self.flying() {
            self.stop_flight();
        } else if self.speech.speaking() {
            self.speech.stop();
        } else if self.showing_result() {
            self.dismiss_result();
        } else if self.typing_mode() {
            self.close_typing();
        }
    }

    /// Esc cancels listening from whatever app the person is in. During a flight Esc belongs to
    /// the flight, and at a hold the Island has the keyboard.
    pub(super) fn watch_escape(&mut self, ctx: &egui::Context) {
        if self.escape_watch.as_ref().is_some_and(|w| w.pressed()) {
            self.escape();
        }
        let wanted = self.voice.busy() && !self.flying() && !self.quiet;
        if !wanted {
            self.escape_watch = None;
        } else if self.escape_watch.is_none() {
            let wake = ctx.clone();
            self.escape_watch = win::EscapeWatch::start(move || wake.request_repaint());
        }
    }

    fn island_click(&mut self, ctx: &egui::Context, hit: IslandHit, now: f64) {
        match hit {
            // The mark talks through TalkDown / TalkUp; the rest of the shape is not a button.
            IslandHit::Glyph | IslandHit::Body => {}
            IslandHit::Keyboard | IslandHit::Input => self.open_typing(),
            IslandHit::Mic => {
                self.typing = false;
                self.toggle_voice(ctx);
            }
            IslandHit::Mode => {
                self.sync_settings();
                self.settings.live = !self.settings.live;
                self.save_settings();
            }
            IslandHit::Send => {
                self.typing = false;
                self.next_from_voice = false;
                self.start(ctx);
            }
            IslandHit::History => self.open_page(Tab::Flights, now),
            IslandHit::Settings => self.open_settings(now),
            IslandHit::Stop => {
                if self.voice.listening() {
                    self.toggle_voice(ctx);
                } else {
                    self.stop_flight();
                }
            }
            IslandHit::Approve => {
                if self
                    .hold
                    .as_ref()
                    .is_some_and(|h| h.shown.elapsed() >= HOLD_SETTLE)
                {
                    self.answer(HoldAnswer::Approve);
                }
            }
            IslandHit::Cancel => self.answer(HoldAnswer::Cancel),
            IslandHit::Steps => self.show_trace = !self.show_trace,
            IslandHit::Copy => {
                // An answer is copied as it is; without one, what the flight did.
                let done = self
                    .result_parts()
                    .is_some_and(|r| r.tone == ResultTone::Ok);
                ctx.copy_text(if done && !self.log.answer.is_empty() {
                    self.log.answer.clone()
                } else {
                    self.log.to_text()
                });
                self.copied_at = Some(Instant::now());
            }
            IslandHit::Primary => {
                if let Some(e) = self.log.ending.clone() {
                    match e.fix {
                        Some(f) => self.apply_fix(ctx, f),
                        None => {
                            self.dismiss_result();
                            self.open_typing();
                        }
                    }
                }
            }
            IslandHit::Read => {
                self.open_page(Tab::Flights, now);
                if let Some(id) = self.log.log_id {
                    self.show_flight(id);
                }
                self.dismiss_result();
            }
            IslandHit::Dismiss => self.dismiss_result(),
        }
    }

    /// Says the hold's question and the result out loud (when the flight was asked for by
    /// voice), then listens: for a "no" at a hold, for a follow-up after a result.
    pub(super) fn converse(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        let talk = self.voice_flight;
        if let Some(h) = &self.hold {
            let id = Spoken::Hold(h.shown);
            if self.spoken != Some(id) {
                self.spoken = Some(id);
                let question = h.question.clone();
                if talk {
                    if self.settings.speak {
                        self.speech.say(&question, self.voice_pick());
                    }
                    self.listen_after = Some(Purpose::Hold);
                }
            }
        } else if self.showing_result() {
            let id = Spoken::Result(self.log.started);
            if self.spoken != Some(id) {
                self.spoken = Some(id);
                if talk && let Some(r) = self.result_parts() {
                    if self.settings.speak {
                        self.speech.say(aloud(&r.message), self.voice_pick());
                    }
                    if self.settings.follow_up && r.tone == ResultTone::Ok {
                        self.listen_after = Some(Purpose::Follow);
                    }
                }
            }
        } else if matches!(self.spoken, Some(Spoken::Hold(_))) && self.speech.speaking() {
            // The hold was answered mid-sentence.
            self.speech.stop();
        }
        if let Some(p) = self.listen_after
            && !self.speech.speaking()
            && !self.voice.busy()
        {
            self.listen_after = None;
            let still = match p {
                Purpose::Hold => self.hold.is_some(),
                Purpose::Follow => self.showing_result(),
                _ => false,
            };
            if still
                && model::installed().is_some()
                && self.begin_listening(ctx, p)
                && p == Purpose::Follow
            {
                self.voice.follow_until = now + FOLLOW_SECS;
            }
        }
        if self.speech.speaking() {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
    }

    fn fly_view(&self, now: f64) -> IslandView {
        let n = self.log.waypoints.len();
        let flying = self.flying();
        let rows = self
            .log
            .waypoints
            .iter()
            .enumerate()
            .map(|(i, w)| StepRow {
                text: w.text.clone(),
                state: if !self.log.live {
                    StepState::Next
                } else if i + 1 == n && flying {
                    StepState::Now
                } else {
                    StepState::Done
                },
            })
            .collect();
        let act = self
            .log
            .waypoints
            .last()
            .and_then(|w| w.actions.last())
            .or(self.log.loose.last())
            .map(|a| a.text.clone())
            .unwrap_or_default();
        let actions = self.log.loose.len()
            + self
                .log
                .waypoints
                .iter()
                .map(|w| w.actions.len())
                .sum::<usize>();
        let step = self.log.step;
        let secs = self.log.seconds().unwrap_or(0.0);
        let progress = (1.0 - (-(step as f32) / 6.0).exp()).min(0.92);
        let caption = if self.voice.purpose == Purpose::Barge
            && (self.voice.listening() || self.voice.transcribing())
        {
            Some(Caption {
                who: Speaker::You,
                text: if self.voice.partial.is_empty() {
                    "…".into()
                } else {
                    self.voice.partial.clone()
                },
                lit: None,
            })
        } else if let Some((t, Purpose::Barge, at)) = &self.voice.reply
            && now - at < REPLY_SECS
        {
            Some(Caption {
                who: Speaker::You,
                text: t.clone(),
                lit: None,
            })
        } else {
            self.log
                .said
                .last()
                .filter(|l| l.at.elapsed().as_secs_f64() < CAPTION_SECS)
                .map(|l| Caption {
                    who: Speaker::Wingmode,
                    text: l.text.clone(),
                    lit: None,
                })
        };
        IslandView::Fly {
            step: self
                .log
                .waypoints
                .last()
                .map(|w| w.text.clone())
                .unwrap_or_else(|| "Looking at the screen".into()),
            count: format!("{step} · {secs:.0}s"),
            actions: actions as u32,
            progress,
            caption,
            steps: FlySteps {
                asked: self.log.task.clone(),
                rows,
                act,
            },
            passthrough: flying && self.log.live && !self.demo_flying,
            speaking: false,
        }
    }

    fn build_island_view(&self, now: f64) -> IslandView {
        let listening = self.voice.listening();
        let writing = self.voice.transcribing();
        let purpose = self.voice.purpose;

        if let Some(h) = &self.hold {
            let elapsed = h.shown.elapsed();
            let left = HOLD_TIMEOUT.saturating_sub(elapsed);
            // What really happens on a yes comes first and whole: the question may be the
            // model's.
            let mut meta = vec![escape_untrusted_text(&h.deed)];
            meta.extend(h.app.as_deref().map(escape_untrusted_text));
            let hearing = purpose == Purpose::Hold && (listening || writing);
            let reply = if hearing {
                self.voice.partial.clone()
            } else {
                match &self.voice.reply {
                    Some((t, Purpose::Hold, at)) if *at >= self.card_since => t.clone(),
                    _ => String::new(),
                }
            };
            let hint = if says_yes(&reply) {
                // Voice never approves: a hold takes a physical press.
                "Press Enter to confirm".to_string()
            } else if hearing {
                "Say “no” to skip".to_string()
            } else {
                "Enter to approve · Esc to skip".to_string()
            };
            let speaking = self.speech.speaking() && self.spoken == Some(Spoken::Hold(h.shown));
            return IslandView::Hold {
                kicker: "Needs your OK".into(),
                meta: meta.join(" · "),
                question: escape_untrusted_text(&h.question),
                lit: if speaking {
                    self.speech.words_done()
                } else {
                    None
                },
                verb: h.class.verb().to_string(),
                danger: matches!(h.class, RiskClass::Delete | RiskClass::Pay),
                settled: elapsed >= HOLD_SETTLE,
                reply,
                listening: hearing,
                level: if listening { self.voice.level() } else { 0.0 },
                hint,
                countdown: ((left.as_secs_f32() / HOLD_TIMEOUT.as_secs_f32()) * 100.0).round()
                    / 100.0,
                speaking,
            };
        }

        if self.flying() {
            if self.log.waypoints.is_empty() && purpose != Purpose::Barge {
                return IslandView::Listen {
                    said: self.log.task.clone(),
                    tentative: 0,
                    label: ListenLabel::Planning,
                    level: 0.0,
                };
            }
            return self.fly_view(now);
        }

        let follow_open =
            listening && purpose == Purpose::Follow && !self.voice.heard() && !writing;
        if (listening || writing) && !follow_open {
            let said = self.voice.partial.clone();
            let label = if writing {
                ListenLabel::Writing
            } else if self.voice.held(now) {
                ListenLabel::Release
            } else {
                ListenLabel::Listening
            };
            return IslandView::Listen {
                tentative: if writing {
                    0
                } else {
                    said.split_whitespace().count().min(2)
                },
                said,
                label,
                level: if listening { self.voice.level() } else { 0.0 },
            };
        }

        if self.voice.starting() {
            return IslandView::Listen {
                said: self.task.clone(),
                tentative: 0,
                label: ListenLabel::Starting,
                level: 0.0,
            };
        }

        if self.showing_result()
            && let Some(r) = self.result_parts()
        {
            let speaking =
                self.speech.speaking() && self.spoken == Some(Spoken::Result(self.log.started));
            let follow =
                (follow_open || self.listen_after == Some(Purpose::Follow)).then(|| FollowUp {
                    listening: follow_open,
                    level: if follow_open { self.voice.level() } else { 0.0 },
                    secs: FOLLOW_SECS as f32,
                    keys: self.shortcut.label(),
                });
            return IslandView::Result {
                tone: r.tone,
                lead: r.lead.into(),
                meta: r.meta,
                message: r.message,
                lit: if speaking {
                    self.speech.words_done()
                } else {
                    None
                },
                primary: r.primary,
                show_trace: self.show_trace,
                trace: self.trace_lines(),
                copied: self
                    .copied_at
                    .is_some_and(|t| t.elapsed().as_secs_f32() < 1.6),
                follow,
                speaking,
            };
        }

        if self.typing_mode() {
            return self.typing_view(now);
        }

        if let Some(n) = self.notice(now) {
            return IslandView::Notice {
                text: n.text.clone(),
                tone: n.tone,
            };
        }

        if self.hovered {
            return IslandView::Hint {
                keys: self.shortcut.label(),
            };
        }
        IslandView::Idle
    }

    /// Puts the Island on screen as it should look now, and asks for the next look at it.
    pub(super) fn show_island(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        self.retire_result(ctx, now);
        if let Some(n) = self.notice(now) {
            ctx.request_repaint_after(Duration::from_secs_f64((n.until - now).max(0.05)));
        }
        if self.typing_mode() && self.island_keys && !reduced() {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
        let copied = self.copied_at.is_some_and(|t| t.elapsed().as_secs() < 2);
        if self.flying() || self.hold.is_some() || self.voice.listening() || copied {
            ctx.request_repaint_after(Duration::from_millis(120));
        }

        let view = self.build_island_view(now);
        let scale = self.screen.scale * ctx.zoom_factor();
        let area = self.screen.area;
        let next = AeroState {
            passthrough: matches!(
                view,
                IslandView::Fly {
                    passthrough: true,
                    ..
                }
            ),
            view,
            anchor_x: area.x + area.w / 2,
            top_y: area.y + (FROM_TOP * scale).round() as i32,
            scale,
            animate: !reduced(),
        };
        if self.shown.as_ref() != Some(&next) {
            self.shown = Some(next.clone());
            self.island.show(next);
        }
        if std::mem::take(&mut self.take_keys) {
            win::allow_focus();
            self.island.focus();
        }
    }

    /// A result stays to be read; one that nobody touches leaves after a while.
    fn retire_result(&mut self, ctx: &egui::Context, now: f64) {
        if !self.showing_result() {
            return;
        }
        let ok = self
            .log
            .ending
            .as_ref()
            .is_some_and(|e| !e.bad && e.fix.is_none());
        let linger = if ok {
            RESULT_LINGER_OK + self.log.answer.chars().count() as f64 * READ_SECS
        } else {
            RESULT_LINGER_PROBLEM
        };
        let in_use = self.island_keys
            || self.hovered
            || !self.task.trim().is_empty()
            || (self.show_trace && self.log.live)
            || self.voice.busy()
            || self.speech.speaking()
            || self.listen_after.is_some();
        if in_use {
            // The time starts when they are through with it.
            self.card_since = now;
        }
        if now - self.card_since > linger {
            self.dismiss_result();
        } else {
            ctx.request_repaint_after(Duration::from_secs(1));
        }
    }
}
