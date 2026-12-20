//! Made-up states for `--demo NAME`, to look at every panel without flying.

use std::time::{Duration, Instant};

use wingmode_core::{RiskClass, Usage};
use wingmode_flightlog::{ActionRow, FlightDetail, FlightRow, WaypointRow};

use super::{Panel, WingmodeApp};
use crate::flight::HoldRequest;
use crate::model::{Ending, Fix, Line, Log, Waypoint, friendly_error};

fn ago(s: f32) -> Instant {
    Instant::now() - Duration::from_secs_f32(s)
}

fn ms_ago(min: i64) -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
        - min * 60_000
}

fn row(id: i64, min: i64, task: &str, outcome: &str, live: bool, steps: u32) -> FlightRow {
    FlightRow {
        id,
        started_ms: ms_ago(min),
        ended_ms: Some(ms_ago(min) + 8_000 + steps as i64 * 1_900),
        task: task.into(),
        model: "claude-haiku-5-5".into(),
        live,
        outcome: Some(outcome.into()),
        steps,
        actions: steps + 2,
        input_tokens: 2_000 * steps as u64,
        cached_tokens: 700 * steps as u64,
        output_tokens: 110 * steps as u64,
        error: None,
    }
}

/// The open flight in the history demo.
pub fn detail(rows: &[FlightRow], id: i64) -> Option<FlightDetail> {
    let flight = rows.iter().find(|r| r.id == id)?.clone();
    let a = |wp: u32, line: &str, verdict: &str| ActionRow {
        step: wp,
        waypoint: Some(wp),
        line: line.into(),
        tier: "tree".into(),
        class: "safe".into(),
        verdict: verdict.into(),
        why: String::new(),
        status: "ran".into(),
        at_ms: flight.started_ms,
    };
    Some(FlightDetail {
        waypoints: vec![
            WaypointRow {
                n: 1,
                text: "Open Outlook".into(),
                at_ms: flight.started_ms,
            },
            WaypointRow {
                n: 2,
                text: "Write the reply".into(),
                at_ms: flight.started_ms,
            },
        ],
        actions: vec![
            a(1, "key win", "go"),
            a(1, "type \"outlook\\n\"", "go"),
            a(2, "click e14  · Reply", "go"),
            a(2, "type e9 \"Hi Marta, Friday works for me\"", "go"),
            a(2, "click e21  · Send", "approved"),
        ],
        flight,
    })
}

impl WingmodeApp {
    pub(super) fn demo(&mut self, which: &str) {
        self.task = "Reply to Marta that Friday works and attach the deck".into();
        self.typed = self.task.clone();
        self.start_now = false;
        self.panel = Panel::Log;
        self.settings.onboarded = true;
        self.settings.live = which != "preview";
        self.log = Log {
            task: self.task.clone(),
            model: "claude-haiku-5-5".into(),
            live: true,
            step: 6,
            max_steps: 15,
            started: Some(ago(14.2)),
            waypoints: vec![
                Waypoint {
                    n: 1,
                    text: "Open Outlook".into(),
                    actions: vec![
                        Line::at("key win", ago(13.9)),
                        Line::at("type \"outlook\\n\"", ago(13.5)),
                    ],
                    started: ago(14.0),
                    took: Some(2.1),
                },
                Waypoint {
                    n: 2,
                    text: "Find Marta's thread".into(),
                    actions: vec![
                        Line::at("click e7  · Search", ago(11.5)),
                        Line::at("type e7 \"Marta deck\"", ago(10.9)),
                        Line::at("click e31  · Re: Q1 review", ago(8.0)),
                    ],
                    started: ago(11.9),
                    took: Some(5.4),
                },
                Waypoint {
                    n: 3,
                    text: "Write the reply".into(),
                    actions: vec![
                        Line::at("click e14  · Reply", ago(5.9)),
                        Line::at("type e9 \"Hi Marta, Friday works for me…\"", ago(4.0)),
                    ],
                    started: ago(6.5),
                    took: None,
                },
            ],
            usage: Usage {
                input_tokens: 11_840,
                cached_input_tokens: 4_362,
                output_tokens: 1_210,
            },
            ..Log::default()
        };
        self.recents = vec![
            "Reply to Marta that Friday works and attach the deck".into(),
            "Rename the screenshots on the desktop by date".into(),
            "Turn on dark mode in Windows settings".into(),
            "Find the cheapest train to Kraków on Friday morning".into(),
            "Open Notepad and write a shopping list for pancakes".into(),
        ];
        self.history.rows = vec![
            row(
                42,
                3,
                "Reply to Marta that Friday works and attach the deck",
                "done",
                true,
                9,
            ),
            row(
                41,
                26,
                "Rename the screenshots on the desktop by date",
                "you took the controls",
                true,
                4,
            ),
            row(
                40,
                95,
                "Turn on dark mode in Windows settings",
                "done",
                true,
                5,
            ),
            row(
                39,
                180,
                "Find the cheapest train to Kraków on Friday morning",
                "preview",
                false,
                1,
            ),
            {
                let mut r = row(
                    38,
                    1_500,
                    "Book a table for two at Szara on Saturday",
                    "declined",
                    true,
                    7,
                );
                r.outcome = Some("declined".into());
                r
            },
            {
                let mut r = row(
                    37,
                    3_000,
                    "Open Notepad and write a shopping list for pancakes",
                    "done",
                    true,
                    0,
                );
                r.outcome = None;
                r.error = Some("Could not reach Claude. Check the internet connection.".into());
                r.steps = 0;
                r.input_tokens = 0;
                r
            },
        ];
        match which {
            "hold" => {
                self.demo_flying = true;
                self.hold = Some(HoldRequest::detached(
                    RiskClass::Send,
                    "Send this reply to Marta Nowak?",
                    Some("click e21  · Send"),
                    3,
                ));
                self.focus_cancel = true;
            }
            "done" => {
                self.panel = Panel::None;
                self.log.step = 9;
                self.log.waypoints[2].took = Some(4.8);
                self.log.waypoints[2]
                    .actions
                    .push(Line::at("click e21  · Send  · you approved", ago(1.0)));
                self.log.ended = Some(19.6);
                self.log.log_id = Some(42);
                self.log.said.push(Line::at(
                    "Replied to Marta with the deck attached.",
                    ago(0.8),
                ));
                self.log.ending = Some(Ending::ok("Done in 9 steps, 11 actions.", None));
            }
            "error" => {
                self.log.step = 2;
                self.log.waypoints.truncate(1);
                self.log.ended = Some(3.1);
                self.log.ending = Some(friendly_error(
                    "model request failed: Claude: 401 Unauthorized: invalid x-api-key",
                ));
            }
            "preview" => {
                self.log.live = false;
                self.log.step = 1;
                self.log.waypoints.clear();
                self.log.show_plan(vec![
                    "wp \"Open Outlook\"".into(),
                    "key win".into(),
                    "type \"outlook\\n\"".into(),
                    "wait 900ms".into(),
                    "wp \"Find Marta's thread\"".into(),
                    "click e7".into(),
                ]);
                self.log.ended = Some(1.2);
                self.log.usage = Usage {
                    input_tokens: 1_995,
                    cached_input_tokens: 727,
                    output_tokens: 88,
                };
                self.log.ending = Some(Ending::ok(
                    "Preview only: nothing was touched. Run it to let Wingmode fly this plan.",
                    Some(Fix::RunLive),
                ));
            }
            "idle" => {
                self.panel = Panel::None;
                self.task.clear();
                self.typed.clear();
                self.recents.clear();
                self.idle_pinned = false;
                self.idle_hover = false;
                self.focus_task = false;
                self.demo_force_reveal = Some(0.0);
                self.hide_after_first = true;
            }
            "idle-hover" => {
                self.panel = Panel::None;
                self.task.clear();
                self.typed.clear();
                self.recents.clear();
                self.idle_pinned = true;
                self.idle_hover = true;
                self.demo_force_reveal = Some(1.0);
                self.hide_after_first = true;
            }
            "flying" => {
                self.panel = Panel::None;
                self.demo_flying = true;
            }
            "settings" => self.panel = Panel::Settings,
            w if w.starts_with("voice") => self.demo_voice(w),
            "history" => {
                self.panel = Panel::History;
                self.history.open = Some(42);
                self.history.detail = detail(&self.history.rows, 42);
            }
            "recents" => {
                self.panel = Panel::None;
                self.task.clear();
                self.typed.clear();
                self.recall = Some(1);
                self.idle_pinned = true;
            }
            w if w.starts_with("welcome") => {
                self.panel = Panel::Welcome;
                self.settings.onboarded = false;
                self.welcome_step = match w {
                    "welcome2" => 1,
                    "welcome3" => 2,
                    _ => 0,
                };
                self.task.clear();
            }
            _ => self.demo_flying = true,
        }
    }
}
