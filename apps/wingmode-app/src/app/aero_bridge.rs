//! Connects `WingmodeApp` state to the 1:1 per-pixel transparent `AeroSurface` layered window.

use std::time::Instant;

use eframe::egui;
use wingmode_core::{RiskClass, escape_untrusted_text};
use wingmode_overlay::{AeroBead, AeroEvent, AeroHit, AeroHold, AeroState, AeroView, BeadKind};

use super::{ORB_OFFSET_ABOVE_TOP, Panel, WingmodeApp};
use crate::flight::{HOLD_TIMEOUT, HoldAnswer};
use crate::model::Fix;
use crate::settings;
use crate::widgets::{reduced, verb};
use crate::win::{self, Hwnd};

impl WingmodeApp {
    /// True when the 1:1 Aero Liquid layered window owns the UI (instead of the `eframe` card).
    pub(super) fn aero_owns_ui(&self) -> bool {
        self.aero.is_some()
            && (self.hold.is_some()
                || self.voice.listening()
                || self.voice.transcribing()
                || matches!(self.panel, Panel::None | Panel::Log))
    }

    pub(super) fn drain_aero(&mut self, ctx: &egui::Context) {
        let mut events = Vec::new();
        if let Some(aero) = &self.aero {
            while let Some(ev) = aero.try_recv() {
                events.push(ev);
            }
        }
        let now = ctx.input(|i| i.time);
        for ev in events {
            match ev {
                AeroEvent::Char(ch) => {
                    if self.idle_mode() {
                        self.task.push(ch);
                        self.typed = self.task.clone();
                        self.recall = None;
                        self.idle_pinned = true;
                    }
                }
                AeroEvent::Backspace => {
                    if self.idle_mode() {
                        self.task.pop();
                        self.typed = self.task.clone();
                        self.recall = None;
                    }
                }
                AeroEvent::Submit => {
                    if self.voice.listening() {
                        self.toggle_voice(ctx);
                    } else if self.idle_mode() {
                        self.start(ctx);
                    }
                }
                AeroEvent::Escape => {
                    if self.hold.is_some() {
                        self.answer(HoldAnswer::Cancel);
                    } else if self.voice.listening() {
                        self.cancel_listening();
                    } else if self.flying() {
                        self.stop_flight();
                    } else if self.panel == Panel::Log {
                        self.set_panel(now, Panel::None);
                    } else {
                        self.put_away();
                    }
                }
                AeroEvent::HistoryUp | AeroEvent::HistoryDown => {
                    if self.idle_mode() && !self.recents.is_empty() {
                        let down = matches!(ev, AeroEvent::HistoryDown);
                        let n = self.recents.len();
                        let next = match (self.recall, down) {
                            (None, true) => Some(0),
                            (None, false) => Some(n - 1),
                            (Some(i), true) if i + 1 < n => Some(i + 1),
                            (Some(_), true) => None,
                            (Some(0), false) => None,
                            (Some(i), false) => Some(i - 1),
                        };
                        self.recall = next;
                        self.task = match next {
                            Some(i) => self.recents[i].clone(),
                            None => self.typed.clone(),
                        };
                        self.idle_pinned = true;
                    }
                }
                AeroEvent::ToggleMic => {
                    if self.hold.is_none() {
                        self.toggle_voice(ctx);
                    }
                }
                AeroEvent::Paste(text) => {
                    if self.idle_mode() {
                        self.task.push_str(&text);
                        self.typed = self.task.clone();
                        self.recall = None;
                        self.idle_pinned = true;
                    }
                }
                AeroEvent::FocusChanged(focused) => {
                    self.aero_focused = focused;
                    if !focused && self.idle_mode() && self.task.trim().is_empty() && !self.quiet {
                        self.idle_pinned = false;
                    }
                }
                AeroEvent::HoverState(h) => {
                    self.idle_hover = h;
                }
                AeroEvent::Click(hit) => match hit {
                    AeroHit::Orb => {
                        if self.idle_mode() {
                            self.idle_pinned = true;
                        }
                    }
                    AeroHit::Input => {
                        self.idle_pinned = true;
                    }
                    AeroHit::ModeToggle => {
                        self.settings.live = !self.settings.live;
                        self.settings.save();
                    }
                    AeroHit::Mic => {
                        if self.hold.is_none() {
                            self.toggle_voice(ctx);
                        }
                    }
                    AeroHit::History => {
                        self.load_history();
                        self.set_panel(now, Panel::History);
                        self.show_eframe_window();
                    }
                    AeroHit::Settings => {
                        self.set_panel(now, Panel::Settings);
                        self.show_eframe_window();
                    }
                    AeroHit::Send => {
                        self.start(ctx);
                    }
                    AeroHit::Stop => {
                        if self.voice.listening() {
                            self.toggle_voice(ctx);
                        } else {
                            self.stop_flight();
                        }
                    }
                    AeroHit::PillBody => {
                        if self.panel == Panel::Log {
                            self.set_panel(now, Panel::None);
                        } else {
                            self.set_panel(now, Panel::Log);
                        }
                    }
                    AeroHit::TraceToggle => {
                        self.show_trace = !self.show_trace;
                    }
                    AeroHit::Copy => {
                        ctx.copy_text(self.log.to_text());
                        self.copied_at = Some(Instant::now());
                    }
                    AeroHit::ActionPrimary => {
                        if let Some(e) = self.log.ending.clone() {
                            match e.fix {
                                Some(f) => self.apply_fix(ctx, f),
                                None => {
                                    self.task.clear();
                                    self.typed.clear();
                                    self.set_panel(now, Panel::None);
                                    self.idle_pinned = true;
                                    if let Some(a) = &self.aero {
                                        a.focus();
                                    }
                                }
                            }
                        }
                    }
                    AeroHit::HoldApprove => {
                        let settled = self.hold.as_ref().is_some_and(|h| {
                            h.shown.elapsed() >= std::time::Duration::from_millis(400)
                        });
                        if settled {
                            self.answer(HoldAnswer::Approve);
                        }
                    }
                    AeroHit::HoldEdit => self.answer(HoldAnswer::EditFirst),
                    AeroHit::HoldCancel => self.answer(HoldAnswer::Cancel),
                },
            }
        }
    }

    pub(super) fn show_eframe_window(&mut self) {
        self.last_aero = None;
        if let Some(aero) = &self.aero {
            aero.hide();
        }
        self.idle_hidden = false;
        self.live_hidden = false;
        if self.quiet {
            win::show_quietly(self.hwnd);
        } else {
            win::bring_to_front(self.hwnd);
        }
    }

    fn build_aero_view(&self) -> AeroView {
        if let Some(h) = &self.hold {
            let danger = matches!(h.class, RiskClass::Delete | RiskClass::Pay);
            let elapsed = h.shown.elapsed();
            let settled = elapsed >= std::time::Duration::from_millis(400);
            let left = HOLD_TIMEOUT.saturating_sub(elapsed);
            let secs = left.as_secs();
            let countdown_label = if secs >= 60 {
                format!("{}m", secs.div_ceil(60))
            } else {
                format!("{secs}s")
            };
            let mut sub_parts = Vec::new();
            if let Some(a) = &h.app {
                sub_parts.push(escape_untrusted_text(a));
            }
            if let Some(wt) = &h.waypoint_text
                && !wt.is_empty()
            {
                sub_parts.push(escape_untrusted_text(wt));
            }
            sub_parts.push(crate::widgets::class_word(h.class).to_string());
            let mut detail_parts = Vec::new();
            if h.waypoint > 0 {
                detail_parts.push(format!("WP {:02}", h.waypoint));
            }
            if let Some(n) = &h.next {
                detail_parts.push(escape_untrusted_text(n));
            }
            if !h.why.is_empty() {
                detail_parts.push(escape_untrusted_text(&h.why));
            }
            return AeroView::Hold {
                hold: AeroHold {
                    question: escape_untrusted_text(&h.question),
                    subtitle: sub_parts.join(" · "),
                    detail: detail_parts.join(" · "),
                    verb: verb(h.class).to_string(),
                    danger,
                    settled,
                    countdown_label,
                    countdown_frac: ((left.as_secs_f32() / HOLD_TIMEOUT.as_secs_f32()) * 100.0)
                        .round()
                        / 100.0,
                },
            };
        }

        if self.voice.listening() || self.voice.transcribing() {
            return AeroView::Listening {
                transcribing: self.voice.transcribing(),
                level: self.voice.level(),
            };
        }

        if self.panel == Panel::Log {
            let flying = self.flying();
            let ending = self.log.ending.as_ref();
            let done_ok = ending.is_some_and(|e| !e.bad);
            let error_tone = ending.is_some_and(|e| e.bad);
            let n = self.log.waypoints.len();
            let beads: Vec<AeroBead> = self
                .log
                .waypoints
                .iter()
                .enumerate()
                .map(|(i, w)| {
                    let kind = if !self.log.live {
                        BeadKind::Next
                    } else if i + 1 == n && flying {
                        BeadKind::Now
                    } else {
                        BeadKind::Done
                    };
                    AeroBead {
                        text: w.text.clone(),
                        kind,
                    }
                })
                .collect();
            let title = if let Some(w) = self.log.waypoints.last() {
                w.text.clone()
            } else if done_ok {
                "Done".into()
            } else if error_tone {
                "Stopped".into()
            } else {
                "Flying".into()
            };
            let meta = if !self.log.live {
                "Preview".into()
            } else if done_ok {
                format!("{} steps", self.log.step)
            } else if flying {
                "Live".into()
            } else {
                String::new()
            };
            let (whisper, whisper_sub) = if let Some(e) = ending {
                (e.text.clone(), self.log.said.last().map(|l| l.text.clone()))
            } else {
                let live_line = self
                    .log
                    .waypoints
                    .last()
                    .and_then(|w| w.actions.last())
                    .map(|a| a.text.clone())
                    .or_else(|| {
                        self.log
                            .waypoints
                            .last()
                            .map(|w| format!("Working on “{}”", w.text))
                    })
                    .unwrap_or_else(|| "Looking at the screen…".into());
                (live_line, None)
            };
            let u = &self.log.usage;
            let mut tel_parts = Vec::new();
            if flying && self.log.max_steps > 0 && self.log.step > 0 {
                tel_parts.push(format!("{}/{}", self.log.step, self.log.max_steps));
            }
            if let Some(t) = self.log.seconds() {
                tel_parts.push(format!("{t:.1}s"));
            }
            if u.input_tokens > 0
                && let Some(c) = settings::cost(
                    &self.log.model,
                    u.input_tokens,
                    u.cached_input_tokens,
                    u.output_tokens,
                )
            {
                tel_parts.push(format!("${c:.4}"));
            }
            let mut trace_lines = Vec::new();
            for a in &self.log.loose {
                trace_lines.push(a.text.clone());
            }
            for w in &self.log.waypoints {
                for a in &w.actions {
                    trace_lines.push(a.text.clone());
                }
            }
            let copied = self
                .copied_at
                .is_some_and(|t| t.elapsed().as_secs_f32() < 1.6);
            let primary_action = ending.map(|e| match e.fix {
                Some(Fix::RunLive) => "Run it".into(),
                Some(Fix::OpenSettings) => "Open settings".into(),
                Some(Fix::TryAgain) => "Try again".into(),
                None => "New task".into(),
            });
            return AeroView::Expanded {
                title,
                meta,
                beads,
                whisper,
                whisper_sub,
                telemetry: tel_parts.join(" · "),
                show_trace: self.show_trace,
                trace_lines,
                copied,
                primary_action,
                done_tone: done_ok,
                error_tone,
                flying,
            };
        }

        if self.flying() {
            let wp = self
                .log
                .waypoints
                .last()
                .map(|w| w.text.clone())
                .unwrap_or_default();
            return AeroView::Flying { waypoint: wp };
        }

        if let Some(end) = &self.log.ending
            && !end.bad
        {
            let secs = self
                .log
                .seconds()
                .map(|t| format!("{t:.1}s"))
                .unwrap_or_default();
            let steps = match self.log.step {
                0 => String::new(),
                1 => "1 step".into(),
                n => format!("{n} steps"),
            };
            let parts: Vec<String> = [steps, secs]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect();
            return AeroView::Done {
                summary: parts.join(" · "),
            };
        }

        AeroView::Idle {
            reveal: 0.0,
            task: self.task.clone(),
            live: self.settings.live,
            focused: self.aero_focused,
            caret_on: true,
        }
    }

    pub(super) fn sync_aero(&mut self, ctx: &egui::Context) {
        if self.aero.is_none() {
            return;
        }
        let owns = self.aero_owns_ui();
        if !owns || self.live_hidden {
            if self.last_aero.take().is_some()
                && let Some(aero) = &self.aero
            {
                aero.hide();
            }
            return;
        }
        // Keep the opaque `eframe` window hidden whenever AeroSurface owns the UI.
        if win::is_visible(self.hwnd) && !self.hide_after_first {
            win::hide(self.hwnd);
            self.idle_hidden = true;
        }
        // Hide the separate companion OrbOverlay when AeroSurface draws the rosette itself.
        self.hide_orb();

        let scale = ctx.pixels_per_point();
        let orb_cy = self.orb_anchor.1 - (ORB_OFFSET_ABOVE_TOP * scale).round() as i32;
        let view = self.build_aero_view();
        let pinned = self.idle_pinned || !self.task.trim().is_empty();
        let next = AeroState {
            view,
            anchor_x: self.orb_anchor.0,
            orb_cy,
            scale,
            animate: !reduced(),
            pinned,
            force_reveal: self.demo_force_reveal,
        };
        if let Some(aero) = &self.aero {
            if self.last_aero.as_ref() != Some(&next) {
                self.last_aero = Some(next.clone());
                aero.show(next);
            }
            if self.shortcut_focus_aero {
                self.shortcut_focus_aero = false;
                aero.focus();
            }
        }
    }

    #[allow(dead_code)]
    pub(super) fn aero_restore_previous(&self) {
        win::restore_focus(Hwnd(
            self.shortcut
                .previous
                .load(std::sync::atomic::Ordering::SeqCst),
        ));
    }
}
