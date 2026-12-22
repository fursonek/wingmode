//! `wingmode log`: read the flight log on this computer.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use clap::Subcommand;
use wingmode_core::escape_untrusted_text;
use wingmode_flightlog::{FlightDetail, FlightRow, Store};

use crate::term::{danger, ice, muted, text, volt};

#[derive(Subcommand)]
pub enum LogCmd {
    /// List recent flights, or show one with its waypoints, actions and decisions.
    Show {
        /// A flight id from the list.
        id: Option<i64>,
        /// Show the newest flight in full.
        #[arg(long)]
        last: bool,
        /// How many flights to list.
        #[arg(long, default_value_t = 20)]
        limit: u32,
    },
    /// Write flights as JSON (one flight, or the newest ones).
    Export {
        id: Option<i64>,
        #[arg(long, default_value_t = 100)]
        limit: u32,
        /// Write to this file instead of standard output.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Delete every flight from the log.
    Clear {
        /// Do it without asking.
        #[arg(long)]
        yes: bool,
    },
}

fn ago(ms: i64) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64);
    let s = (now - ms).max(0) / 1000;
    match s {
        0..=59 => format!("{s} s ago"),
        60..=3599 => format!("{} min ago", s / 60),
        3600..=86_399 => format!("{} h ago", s / 3600),
        _ => format!("{} d ago", s / 86_400),
    }
}

fn outcome(f: &FlightRow) -> String {
    match (f.outcome.as_deref(), f.ended_ms) {
        (Some("done"), _) => volt("done"),
        (Some("error"), _) => danger("error"),
        (Some(o), _) => ice(o),
        (None, _) => muted("unfinished"),
    }
}

fn list(store: &Store, limit: u32) -> anyhow::Result<()> {
    let flights = store.flights(limit)?;
    if flights.is_empty() {
        println!("{}", muted("No flights yet."));
        return Ok(());
    }
    for f in flights {
        println!(
            "{}  {}  {}  {}",
            muted(&format!("#{:<4}", f.id)),
            outcome(&f),
            escape_untrusted_text(&f.task),
            muted(&format!(
                "· {} · {} · {} actions · {}",
                if f.live { "fly" } else { "preview" },
                f.model,
                f.actions,
                ago(f.started_ms)
            ))
        );
    }
    Ok(())
}

fn show(d: &FlightDetail) {
    let f = &d.flight;
    let task = escape_untrusted_text(&f.task);
    println!("{}  {task}", muted(&format!("#{}", f.id)));
    println!(
        "{}",
        muted(&format!(
            "{} · {} · {} · {} steps · {}→{} tokens ({} cached)",
            if f.live { "fly" } else { "preview" },
            f.model,
            ago(f.started_ms),
            f.steps,
            f.input_tokens,
            f.output_tokens,
            f.cached_tokens
        ))
    );
    let mut wp = None;
    for a in &d.actions {
        if a.waypoint != wp {
            wp = a.waypoint;
            if let Some(n) = wp
                && let Some(w) = d.waypoints.iter().find(|w| w.n == n)
            {
                println!(
                    "{}  {}",
                    volt(&format!("WP {n:02}")),
                    escape_untrusted_text(&w.text)
                );
            }
        }
        let verdict = match a.verdict.as_str() {
            "go" => muted("go"),
            "approved" => ice("approved by you"),
            "declined" => ice("declined"),
            other => danger(other),
        };
        let class = if a.class == "safe" {
            String::new()
        } else {
            format!(" {}", danger(&a.class))
        };
        // Old flights have no words for what they did, only the line.
        let (words, line) = if a.deed.is_empty() {
            (&a.line, a.tier.clone())
        } else {
            (&a.deed, format!("{} · {}", a.line, a.tier))
        };
        println!(
            "        {}  {}{class}  {}{}",
            escape_untrusted_text(words),
            muted(&escape_untrusted_text(&line)),
            verdict,
            if a.why.is_empty() {
                String::new()
            } else {
                muted(&format!("  ({})", a.why))
            }
        );
        if a.status == "skipped" {
            println!("          {}", muted("skipped"));
        }
    }
    for w in &d.waypoints {
        if !d.actions.iter().any(|a| a.waypoint == Some(w.n)) {
            println!(
                "{}  {}",
                volt(&format!("WP {:02}", w.n)),
                escape_untrusted_text(&w.text)
            );
        }
    }
    let end = match &f.error {
        Some(e) => format!("{} {e}", danger("error:")),
        None => outcome(f),
    };
    println!("{end}");
    if !f.answer.is_empty() {
        println!("\n{}", text(&f.answer, ""));
    }
}

pub fn run(what: LogCmd) -> anyhow::Result<ExitCode> {
    let store = Store::open_default()?;
    match what {
        LogCmd::Show { id, last, limit } => {
            let id = match (id, last) {
                (Some(id), _) => Some(id),
                (None, true) => store.last_id()?,
                (None, false) => None,
            };
            match id {
                Some(id) => match store.detail(id)? {
                    Some(d) => show(&d),
                    None => anyhow::bail!("no flight #{id}"),
                },
                None if last => println!("{}", muted("No flights yet.")),
                None => list(&store, limit)?,
            }
        }
        LogCmd::Export { id, limit, out } => {
            let flights: Vec<FlightDetail> = match id {
                Some(id) => store.detail(id)?.into_iter().collect(),
                None => store
                    .flights(limit)?
                    .into_iter()
                    .filter_map(|f| store.detail(f.id).ok().flatten())
                    .collect(),
            };
            let json = serde_json::to_string_pretty(&flights)?;
            match out {
                Some(p) => {
                    std::fs::write(&p, json)?;
                    println!("{} {}", muted("wrote"), p.display());
                }
                None => println!("{json}"),
            }
        }
        LogCmd::Clear { yes } => {
            if !yes {
                use std::io::{BufRead, Write};
                print!("Delete every flight from the log? [y/N] ");
                std::io::stdout().flush()?;
                let mut line = String::new();
                std::io::stdin().lock().read_line(&mut line)?;
                if !matches!(line.trim(), "y" | "Y" | "yes") {
                    println!("{}", muted("Kept."));
                    return Ok(ExitCode::SUCCESS);
                }
            }
            let n = store.clear()?;
            println!("{}", muted(&format!("Deleted {n} flights.")));
        }
    }
    Ok(ExitCode::SUCCESS)
}
