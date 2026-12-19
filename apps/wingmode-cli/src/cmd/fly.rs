use std::io::{BufRead, Write};
use std::process::ExitCode;

use wingmode_agent::{
    FlightEvent, FlightOptions, Logbook, Operator, Outcome, PhysicalApproval, ReviewRequest, fly,
};
use wingmode_core::{RiskClass, escape_untrusted_text};
use wingmode_models::AnyProvider;

use crate::platform;
use crate::term::{danger, ice, muted, volt};

/// The terminal stands in for the command bar, review card and flight log until M4.
struct Terminal {
    live: bool,
    watch: platform::Watch,
    log: Logbook,
}

impl Operator for Terminal {
    fn confirm(&mut self, req: &ReviewRequest) -> Option<PhysicalApproval> {
        let caption = match req.class {
            RiskClass::Delete | RiskClass::Pay => danger("HOLDING · YOUR OK"),
            _ => ice("HOLDING · YOUR OK"),
        };
        println!();
        println!("  {caption}");
        println!("  {}", escape_untrusted_text(&req.question));
        println!(
            "  {}",
            muted(&format!(
                "next: {}",
                escape_untrusted_text(&req.action.to_string())
            ))
        );
        if !req.why.is_empty() {
            println!(
                "  {}",
                muted(&format!("why: {}", escape_untrusted_text(&req.why)))
            );
        }
        print!("  {} ", muted("[y] go ahead   [N] cancel ›"));
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        let read = std::io::stdin().lock().read_line(&mut line);
        // Typing the answer is not taking the controls.
        self.watch.reset();
        if read.is_err() || !matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
            return None;
        }
        let yes = platform::approval(req);
        if yes.is_none() {
            println!(
                "  {}",
                danger("no physical key press seen; a hold needs your own hands")
            );
        }
        yes
    }

    fn stop_requested(&mut self) -> bool {
        self.watch.taken()
    }

    fn event(&mut self, ev: FlightEvent<'_>) {
        self.log.event(&ev);
        match ev {
            FlightEvent::Step { n } => tracing::debug!(step = n, "step"),
            FlightEvent::Tier(_) => {}
            FlightEvent::Planned {
                actions,
                usage,
                encode,
                model,
                first_line,
                tier,
            } => {
                let first = first_line
                    .map(|d| format!(" · first line {:.2} s", d.as_secs_f64()))
                    .unwrap_or_default();
                println!(
                    "{}",
                    muted(&format!(
                        "  planned {} lines · tier={tier} · model {:.2} s{first} · encode {} ms · {}→{} tokens ({} cached)",
                        actions.len(),
                        model.as_secs_f64(),
                        encode.as_millis(),
                        usage.input_tokens,
                        usage.output_tokens,
                        usage.cached_input_tokens
                    ))
                );
                if !self.live {
                    for a in actions {
                        println!("    {a}");
                    }
                }
            }
            FlightEvent::Waypoint { n, text } => {
                println!(
                    "{}  {}",
                    volt(&format!("WP {n:02}")),
                    escape_untrusted_text(text)
                )
            }
            FlightEvent::Act(a) => {
                println!("        {}", muted(&escape_untrusted_text(&a.to_string())))
            }
            FlightEvent::Skipped { action, why } => {
                println!(
                    "        {} {}",
                    danger("skipped"),
                    muted(&format!(
                        "{}: {}",
                        escape_untrusted_text(&action.to_string()),
                        escape_untrusted_text(why)
                    ))
                )
            }
            FlightEvent::Say(text) => {
                println!("  {}", ice(&format!("“{}”", escape_untrusted_text(text))))
            }
            FlightEvent::Gate {
                action,
                class,
                verdict,
                why,
            } => tracing::debug!(
                %action,
                class = class.as_str(),
                verdict = verdict.as_str(),
                why,
                "gate"
            ),
        }
    }
}

pub fn run(
    task: String,
    live: bool,
    max_steps: u32,
    monitor: Option<u32>,
    instant: bool,
) -> anyhow::Result<ExitCode> {
    let provider = AnyProvider::from_env_with(super::key::stored)?;
    // One worker thread, so warming the connection runs beside the first capture.
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()?;
    if let AnyProvider::Claude(claude) = &provider {
        rt.block_on(claude.check_credentials())?;
        rt.spawn(claude.warm());
    }
    let mut screen = platform::screen(monitor)?;
    let mut input = platform::injector();
    let mut tree = platform::tree();
    let mut op = Terminal {
        live,
        watch: platform::Watch::start(live),
        log: Logbook::begin(&task, provider.model(), live),
    };
    let opts = FlightOptions {
        live,
        max_steps,
        glide_ms: if instant { 0 } else { 80 },
        ..FlightOptions::new(task)
    };

    if live {
        println!(
            "{}  {}",
            volt("● WINGMODE HAS CONTROL"),
            muted("press Esc twice to take it back")
        );
    } else {
        println!(
            "{}  {}",
            ice("DRY RUN"),
            muted(&format!(
                "{} {} · add --live to act",
                provider.kind().name(),
                provider.model()
            ))
        );
    }

    let result = rt.block_on(fly(
        &mut screen,
        &mut tree,
        &mut input,
        &provider,
        &mut op,
        &opts,
    ));
    let flight_id = op.log.flight_id();
    std::mem::replace(&mut op.log, Logbook::off())
        .finish(&result.as_ref().map(Clone::clone).map_err(|e| e.to_string()));
    if live {
        println!("{}", ice("● YOU HAVE CONTROL"));
    }
    let report = result?;
    let summary = format!(
        "{} steps · {} actions · {}→{} tokens",
        report.steps, report.actions, report.usage.input_tokens, report.usage.output_tokens
    );
    let (word, code) = match report.outcome {
        Outcome::Done => (volt("done"), ExitCode::SUCCESS),
        Outcome::DryRun => (ice("planned"), ExitCode::SUCCESS),
        Outcome::MaxSteps => (danger("step limit reached"), ExitCode::FAILURE),
        Outcome::Stopped => (ice("stopped by you"), ExitCode::SUCCESS),
        Outcome::Declined => (ice("cancelled at your OK"), ExitCode::SUCCESS),
        Outcome::Stuck => (
            "stuck: the same actions kept failing".into(),
            ExitCode::FAILURE,
        ),
    };
    println!("{word}  {}", muted(&summary));
    if let Some(id) = flight_id {
        println!("{}", muted(&format!("flight log: wingmode log show {id}")));
    }
    Ok(code)
}
