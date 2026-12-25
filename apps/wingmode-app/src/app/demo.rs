//! Made-up states for `--demo NAME`, to look at the Island and every page without flying.

use std::time::{Duration, Instant};

use wingmode_config::Settings;
use wingmode_core::{RiskClass, ServiceError, Trouble, Usage};
use wingmode_flightlog::{ActionRow, FlightDetail, FlightRow, WaypointRow};
use wingmode_models::{KeyFrom, Setup, catalog};

use super::WingmodeApp;
use super::settings::Tab;
use super::window::Window;
use crate::flight::HoldRequest;
use crate::model::{Ending, Fix, Line, Log, PlanLine, Waypoint, error_ending};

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
        answer: String::new(),
    }
}

/// A text the person asked for, longer than the card.
const DRAFT: &str = "Subject: Friday works\n\nHi Marta,\n\nFriday at 10 works for me. I have \
moved the numbers for March into the deck and added a slide on returns, since you asked about \
them last time.\n\nThree things I would like to settle when we meet: who signs off the budget \
for April, whether the new packaging goes to all shops or only the two in Kraków, and when the \
next stock count should be.\n\nIf you have a moment before then, slide 7 is the one to look at. \
The drop in week 11 is the closed shop, not the campaign.\n\nSee you on Friday,\nPiotr";

/// The open flight in the demo of the flights page.
pub fn detail(rows: &[FlightRow], id: i64) -> Option<FlightDetail> {
    let flight = rows.iter().find(|r| r.id == id)?.clone();
    if flight.actions == 0 {
        return Some(FlightDetail {
            flight,
            waypoints: Vec::new(),
            actions: Vec::new(),
        });
    }
    let a = |wp: u32, line: &str, deed: &str, verdict: &str| ActionRow {
        step: wp,
        waypoint: Some(wp),
        line: line.into(),
        deed: deed.into(),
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
            a(1, "open \"Outlook\"", "Opens “Outlook”", "go"),
            a(2, "click e14", "Clicks “Reply”", "go"),
            a(
                2,
                "type e9 \"Hi Marta, Friday works for me\"",
                "Types “Hi Marta, Friday works for me” into “Message”",
                "go",
            ),
            a(2, "click e21", "Clicks “Send”", "approved"),
        ],
        flight,
    })
}

impl WingmodeApp {
    pub(super) fn demo(&mut self, which: &str) {
        self.task = "Reply to Marta that Friday works and attach the deck".into();
        self.typed = self.task.clone();
        self.start_now = false;
        self.card = true;
        // Nothing of the person's own is on show: demos end up in screenshots.
        self.settings = Settings {
            onboarded: true,
            live: which != "preview",
            ..Settings::default()
        };
        self.setup = Setup::new(&self.settings);
        if let Ok(s) = &mut self.setup {
            s.key = Some("sk-ant-made-up-key-0000".into());
            s.key_from = KeyFrom::Stored;
        }
        self.log = Log {
            task: self.task.clone(),
            model: "claude-haiku-5-5".into(),
            live: true,
            step: 6,
            price: catalog::price_of("claude-haiku-5-5"),
            started: Some(ago(14.2)),
            waypoints: vec![
                Waypoint {
                    n: 1,
                    text: "Open Outlook".into(),
                    actions: vec![Line::at("Opens “Outlook”", ago(13.9))],
                    started: ago(14.0),
                    took: Some(2.1),
                },
                Waypoint {
                    n: 2,
                    text: "Find Marta's thread".into(),
                    actions: vec![
                        Line::at("Clicks “Search”", ago(11.5)),
                        Line::at("Types “Marta deck”, then presses Enter", ago(10.9)),
                        Line::at("Clicks “Re: Q1 review”", ago(8.0)),
                    ],
                    started: ago(11.9),
                    took: Some(5.4),
                },
                Waypoint {
                    n: 3,
                    text: "Write the reply".into(),
                    actions: vec![
                        Line::at("Clicks “Reply”", ago(5.9)),
                        Line::at(
                            "Types “Hi Marta, Friday works for me” into “Message”",
                            ago(4.0),
                        ),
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
        self.flights.rows = vec![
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
                    "Clicks “Send”",
                ));
            }
            "done" => {
                self.log.step = 9;
                self.log.waypoints[2].took = Some(4.8);
                self.log.waypoints[2]
                    .actions
                    .push(Line::at("Clicks “Send”", ago(1.0)));
                self.log.ended = Some(19.6);
                self.log.log_id = Some(42);
                self.log.answer = "Replied to Marta with the deck attached.".into();
                self.log.ending = Some(Ending::ok("Done in 9 steps, 11 actions.", None));
            }
            "answer" => {
                self.log.task = "Draft a mail to Marta about Friday, do not send it".into();
                self.log.step = 1;
                self.log.waypoints.clear();
                self.log.ended = Some(4.2);
                self.log.log_id = Some(43);
                self.log.answer = DRAFT.into();
                self.log.ending = Some(Ending::ok("Done in 1 step, 0 actions.", None));
            }
            "error" => {
                self.log.step = 2;
                self.log.waypoints.truncate(1);
                self.log.ended = Some(3.1);
                let e = ServiceError::new("Claude", Trouble::Key, "HTTP 401");
                self.log.ending = Some(error_ending(&e.into()));
            }
            "preview" => {
                self.show_trace = true;
                self.log.live = false;
                self.log.step = 1;
                self.log.waypoints.clear();
                self.log.show_plan(vec![
                    PlanLine::Step("Open Outlook".into()),
                    PlanLine::Act("Opens “Outlook”".into()),
                    PlanLine::Step("Find Marta's thread".into()),
                    PlanLine::Act("Clicks “Search”".into()),
                    PlanLine::Act("Types “Marta deck”, then presses Enter".into()),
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
            "idle" | "idle-hover" => {
                self.card = false;
                self.task.clear();
                self.typed.clear();
                self.hovered = which == "idle-hover";
            }
            "notice" => {
                self.card = false;
                self.task.clear();
                self.typed.clear();
                self.point_at_island();
            }
            "flying" => self.demo_flying = true,
            w if w.starts_with("settings") => {
                self.settings.deny = vec!["Signal".into(), "payroll".into(), "mybank.com".into()];
                if w.starts_with("settings-local") {
                    self.settings.provider = "local".into();
                    if w == "settings-local-used" {
                        self.settings.local_url = "http://127.0.0.1:8080/v1".into();
                    }
                    self.setup = Setup::new(&self.settings);
                }
                self.demo_page(match w {
                    "settings-flight" | "settings-advanced" => Tab::Flight,
                    "settings-safety" => Tab::Safety,
                    "settings-tools" | "settings-tools-none" => Tab::Tools,
                    "settings-voice" => Tab::Voice,
                    "settings-app" => Tab::App,
                    "settings-privacy" => Tab::Privacy,
                    "settings-checkup" => Tab::Checkup,
                    _ => Tab::Model,
                });
                if w == "settings-advanced" {
                    self.page.general.advanced = true;
                    self.page.general.show_advanced = true;
                }
                if w == "settings-tools-none" {
                    self.page.tools = Default::default();
                }
            }
            w if w.starts_with("voice") => self.demo_voice(w),
            "history" => {
                self.demo_page(Tab::Flights);
                self.flights.open = Some(42);
                self.flights.detail = detail(&self.flights.rows, 42);
            }
            "history-answer" => {
                self.demo_page(Tab::Flights);
                let mut draft = row(
                    43,
                    1,
                    "Draft a mail to Marta about Friday, do not send it",
                    "done",
                    true,
                    1,
                );
                draft.actions = 0;
                draft.answer = DRAFT.into();
                self.flights.rows.insert(0, draft);
                self.show_flight(43);
            }
            "history-none" => {
                self.demo_page(Tab::Flights);
                self.flights.rows.clear();
            }
            "recents" => {
                self.card = false;
                self.recall = Some(1);
                self.task = self.recents[1].clone();
                self.typing = true;
            }
            "type" | "type-only" | "type-empty" => {
                self.stay_in = (which == "type-only").then(|| "Notepad".into());
                self.card = false;
                self.task = match which {
                    "type-empty" => String::new(),
                    _ => "Write a shopping list for pancakes".into(),
                };
                self.typing = true;
            }
            w if w.starts_with("welcome") => {
                self.demo_page(Tab::Model);
                self.window = Some(Window::Welcome);
                self.settings.onboarded = false;
                let step = match w {
                    "welcome2" => 1,
                    "welcome3" => 2,
                    "welcome4" => 3,
                    _ => 0,
                };
                self.welcome.go(step, 0.0);
            }
            _ => self.demo_flying = true,
        }
    }

    /// Opens the window on `tab`, with the Island at rest.
    pub(super) fn demo_page(&mut self, tab: Tab) {
        self.card = false;
        self.task.clear();
        self.typed.clear();
        self.window = Some(Window::Pages);
        self.open_tab(tab);
    }
}
