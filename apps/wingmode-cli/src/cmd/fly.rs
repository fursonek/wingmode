use std::io::{BufRead, Write};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use wingmode_agent::{
    FlightEvent, FlightOptions, Logbook, Operator, Outcome, PhysicalApproval, ReviewRequest, fly,
};
use wingmode_config::Settings;
use wingmode_core::{Provider, RiskClass, Tools, escape_untrusted_text};
use wingmode_flightlog::logged_line;
use wingmode_mcp::client::{State, Toolbox};
use wingmode_models::Setup;

use crate::platform;
use crate::term::{danger, ice, muted, volt};

/// How long a flight waits for the MCP servers before it goes without the slow ones.
const TOOLS_PATIENCE: Duration = Duration::from_secs(20);

/// The terminal in place of the Island: it asks at a hold and prints the flight.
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
                "yes: {} (`{}`)",
                escape_untrusted_text(&req.deed),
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

    fn touched(&mut self) -> bool {
        self.watch.touched()
    }

    fn event(&mut self, ev: FlightEvent<'_>) {
        self.log.event(&ev);
        match ev {
            FlightEvent::Step { n } => tracing::debug!(step = n, "step"),
            FlightEvent::Tier(_) => {}
            FlightEvent::Planned {
                actions,
                deeds,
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
                    for (a, deed) in actions.iter().zip(deeds) {
                        println!(
                            "    {deed}  {}",
                            muted(&escape_untrusted_text(&a.to_string()))
                        );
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
            FlightEvent::Act {
                action,
                deed,
                secret,
            } => println!(
                "        {deed}  {}",
                muted(&escape_untrusted_text(&logged_line(action, secret)))
            ),
            FlightEvent::Skipped { action, why } => {
                println!(
                    "        {} {}",
                    danger("skipped"),
                    muted(&format!(
                        "{}: {}",
                        // It may have been on its way to a password field.
                        escape_untrusted_text(&logged_line(action, true)),
                        escape_untrusted_text(why)
                    ))
                )
            }
            FlightEvent::Say(text) => {
                println!("{}", ice(&crate::term::text(text, "  ")))
            }
            FlightEvent::Retry { attempt, why } => {
                println!(
                    "  {}",
                    muted(&format!("{why} Trying again ({attempt} of 3)…"))
                )
            }
            FlightEvent::Gate {
                action,
                deed: _,
                class,
                verdict,
                why,
                secret,
            } => tracing::debug!(
                action = logged_line(action, secret),
                class = class.as_str(),
                verdict = verdict.as_str(),
                why,
                "gate"
            ),
        }
    }
}

/// What the command line asks for, on top of the saved settings.
#[derive(clap::Args)]
pub struct FlyArgs {
    /// What to do, in plain words, e.g. "Open Notepad and type hello"
    task: String,
    /// Actually move the mouse and press keys. Without it, Wingmode only shows the plan.
    #[arg(long)]
    live: bool,
    /// Stop after this many look-plan-act steps (default: from the settings)
    #[arg(long)]
    max_steps: Option<u32>,
    /// Stay in this one app: nothing else is seen or touched
    #[arg(long, value_name = "APP")]
    only: Option<String>,
    /// Never see or touch this app, window title or site (may be repeated)
    #[arg(long, value_name = "NAME")]
    deny: Vec<String>,
    /// Ask before every click and key press, not only the risky ones
    #[arg(long)]
    ask_always: bool,
    /// Stop when the model has cost this many US dollars (0: no limit)
    #[arg(long, value_name = "USD")]
    budget: Option<f64>,
    /// Monitor index from `wingmode doctor` (default: the one with the window in front)
    #[arg(long)]
    monitor: Option<u32>,
    /// Jump the pointer instead of gliding (benchmarks).
    #[arg(long)]
    instant: bool,
}

/// Starts the person's MCP servers and waits for them. One that does not start is left out.
fn tools(settings: &Settings) -> anyhow::Result<Arc<dyn Tools>> {
    let toolbox = Toolbox::new(|| {})?;
    toolbox.set(&settings.mcp_servers, settings.local_only);
    toolbox.settle(TOOLS_PATIENCE);
    for s in toolbox.status() {
        let why = match s.state {
            State::Starting => "is still starting",
            State::Failed(ref why) => why,
            State::Off | State::Ready => continue,
        };
        println!("  {} {}", danger(&s.name), muted(why));
    }
    Ok(Arc::new(toolbox))
}

pub fn run(args: FlyArgs) -> anyhow::Result<ExitCode> {
    let mut settings = Settings::load();
    settings.live = args.live;
    settings.ask_always |= args.ask_always;
    settings.deny.extend(args.deny);
    if let Some(n) = args.max_steps {
        settings.max_steps = n.max(1);
    }
    if let Some(b) = args.budget {
        anyhow::ensure!(b.is_finite() && b >= 0.0, "--budget must be 0 or more");
        settings.budget_usd = b;
    }

    let setup = Setup::new(&settings)?;
    let provider = setup.connect()?;
    // One worker thread, so warming the connection runs beside the first capture.
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()?;
    rt.block_on(provider.check_credentials())?;
    rt.spawn(provider.warm());
    // Kept to the end of the flight: the app or an MCP client may want them meanwhile.
    let _controls = args.live.then(platform::Controls::take).transpose()?;
    let mut screen = platform::screen(args.monitor)?;
    let mut input = platform::injector();
    let mut tree = platform::tree();
    let live = args.live;
    let mut op = Terminal {
        live,
        watch: platform::Watch::start(live),
        log: Logbook::begin(&args.task, provider.model(), live),
    };
    let mut opts = FlightOptions::from_settings(args.task, &settings, setup.price());
    opts.policy.only = args.only;
    if args.instant {
        opts.glide_ms = 0;
    }
    if settings.traces {
        opts.trace = wingmode_agent::trace::new_folder(op.log.flight_id());
    }
    if !settings.mcp_servers.is_empty() {
        opts.tools = Some(tools(&settings)?);
    }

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
                setup.name,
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
    let cost = setup
        .price()
        .map(|p| format!(" · ${:.4}", p.cost(report.usage)))
        .unwrap_or_default();
    let summary = format!(
        "{} steps · {} actions · {}→{} tokens{cost}",
        report.steps, report.actions, report.usage.input_tokens, report.usage.output_tokens
    );
    let (word, code) = match report.outcome {
        Outcome::Done => (volt("done"), ExitCode::SUCCESS),
        Outcome::DryRun => (ice("planned"), ExitCode::SUCCESS),
        Outcome::MaxSteps => (danger("step limit reached"), ExitCode::FAILURE),
        Outcome::Stopped => (ice("stopped by you"), ExitCode::SUCCESS),
        Outcome::Declined => (ice("cancelled at your OK"), ExitCode::SUCCESS),
        Outcome::Stuck => (
            danger("stuck: the same actions kept failing"),
            ExitCode::FAILURE,
        ),
        Outcome::OverBudget => (danger("spending limit reached"), ExitCode::FAILURE),
    };
    println!("{word}  {}", muted(&summary));
    if let Some(id) = flight_id {
        println!("{}", muted(&format!("flight log: wingmode log show {id}")));
    }
    Ok(code)
}
