//! `wingmode config`: the settings the app and the command line share.

use std::process::ExitCode;

use anyhow::{Context, bail, ensure};
use clap::Subcommand;
use wingmode_config::settings::{MAX_STEPS, WAIT_SECS};
use wingmode_config::{Secret, Settings, paths};
use wingmode_models::Setup;

use crate::term::{ice, muted, volt};

#[derive(Subcommand)]
pub enum ConfigCmd {
    /// Show every setting (the same as `wingmode config` alone).
    Show,
    /// Change one setting, e.g. `wingmode config set provider gemini`.
    Set {
        /// provider, model, local-url, effort, model-wait, local-only, max-steps, sees, reflex,
        /// ask-always, budget, traces, animations or island-notch
        name: String,
        value: String,
    },
    /// Never see or touch an app, a window title or a site, e.g. `wingmode config deny Signal`.
    Deny { name: String },
    /// Take a name off the list made with `deny`.
    Allow { name: String },
    /// Print where the settings file is.
    Path,
}

fn yes_no(b: bool) -> &'static str {
    if b { "on" } else { "off" }
}

fn on_off(value: &str) -> anyhow::Result<bool> {
    Ok(match value.to_ascii_lowercase().as_str() {
        "on" | "true" | "yes" | "1" => true,
        "off" | "false" | "no" | "0" => false,
        _ => bail!("use on or off, not `{value}`"),
    })
}

fn one_of(value: &str, words: &[&str]) -> anyhow::Result<String> {
    let v = value.to_ascii_lowercase();
    ensure!(
        words.contains(&v.as_str()),
        "use one of {}, not `{value}`",
        words.join(", ")
    );
    Ok(v)
}

/// Changes one setting by its command line name.
fn set(s: &mut Settings, name: &str, value: &str) -> anyhow::Result<()> {
    let value = value.trim();
    match name.to_ascii_lowercase().replace('_', "-").as_str() {
        "provider" => {
            s.provider = Secret::from_word(value)
                .with_context(|| {
                    let ids: Vec<&str> = Secret::ALL.iter().map(|s| s.name()).collect();
                    format!("use one of {}, not `{value}`", ids.join(", "))
                })?
                .name()
                .into();
        }
        "model" => s.set_model(if value == "default" { "" } else { value }),
        "local-url" => {
            ensure!(
                value.is_empty() || value.starts_with("http://") || value.starts_with("https://"),
                "the address starts with http:// or https://"
            );
            s.local_url = value.into();
        }
        "effort" => s.effort = one_of(value, &["low", "medium", "high"])?,
        "model-wait" => {
            let secs: u32 = match value.to_ascii_lowercase().as_str() {
                "auto" => 0,
                v => v
                    .parse()
                    .context("model-wait is a whole number of seconds, or auto")?,
            };
            ensure!(
                secs == 0 || WAIT_SECS.contains(&secs),
                "model-wait goes from {} to {} seconds, or auto",
                WAIT_SECS.start(),
                WAIT_SECS.end()
            );
            s.model_wait_secs = secs;
        }
        "local-only" => s.local_only = on_off(value)?,
        "max-steps" => {
            let n: u32 = value.parse().context("max-steps is a whole number")?;
            ensure!(
                (1..=MAX_STEPS).contains(&n),
                "max-steps goes from 1 to {MAX_STEPS}"
            );
            s.max_steps = n;
        }
        "sees" => s.sees = one_of(value, &["auto", "pixels", "both"])?,
        "reflex" => s.reflex = on_off(value)?,
        "ask-always" => s.ask_always = on_off(value)?,
        "budget" => {
            let usd: f64 = value
                .trim_start_matches('$')
                .parse()
                .context("budget is an amount in US dollars, 0 for no limit")?;
            ensure!(
                usd.is_finite() && usd >= 0.0,
                "budget is 0 (no limit) or more"
            );
            s.budget_usd = usd;
        }
        "traces" => s.traces = on_off(value)?,
        "animations" => s.animations = one_of(value, &["system", "on", "off"])?,
        "island-notch" => s.island_notch = on_off(value)?,
        _ => bail!(
            "no setting called `{name}`; there are provider, model, local-url, effort, model-wait, local-only, max-steps, sees, reflex, ask-always, budget, traces, animations and island-notch"
        ),
    }
    Ok(())
}

fn row(name: &str, value: &str, note: &str) {
    println!("  {:<12}{value}  {}", name, muted(note));
}

fn show(s: &Settings) {
    println!("{}", ice("MODEL"));
    row("provider", &s.provider, "");
    match Setup::new(s) {
        Ok(up) => row(
            "model",
            &up.model,
            if s.model().is_some() {
                ""
            } else {
                "the default"
            },
        ),
        Err(e) => row("model", s.model().unwrap_or("the default"), &e.to_string()),
    }
    row("effort", &s.effort, "how long it thinks");
    match s.model_wait_secs {
        0 => row("model-wait", "auto", "seconds to wait for an answer"),
        n => row(
            "model-wait",
            &n.to_string(),
            "seconds to wait for an answer",
        ),
    }
    row(
        "local-only",
        yes_no(s.local_only),
        "refuse models on the internet",
    );
    if !s.local_url.is_empty() {
        row("local-url", &s.local_url, "");
    }
    println!("{}", ice("FLIGHT"));
    row("max-steps", &s.max_steps.to_string(), "");
    match s.budget() {
        Some(b) => row("budget", &format!("${b:.2}"), "per flight"),
        None => row("budget", "no limit", ""),
    }
    row("sees", &s.sees, "auto, pixels or both");
    row("reflex", yes_no(s.reflex), "simple requests skip the model");
    println!("{}", ice("SAFETY"));
    row(
        "ask-always",
        yes_no(s.ask_always),
        "every action waits for your OK",
    );
    row(
        "deny",
        &if s.deny.is_empty() {
            "nothing".into()
        } else {
            s.deny.join(", ")
        },
        "never seen, never touched",
    );
    row(
        "traces",
        yes_no(s.traces),
        "keep the last flights' screenshots here",
    );
    println!("{}", ice("APP"));
    row("animations", &s.animations, "system, on or off");
    row(
        "island-notch",
        yes_no(s.island_notch),
        "tuck the Island into the top until the pointer nears it",
    );
}

pub fn run(what: Option<ConfigCmd>) -> anyhow::Result<ExitCode> {
    let mut s = Settings::load();
    match what.unwrap_or(ConfigCmd::Show) {
        ConfigCmd::Show => show(&s),
        ConfigCmd::Path => match paths::settings_file() {
            Some(p) => println!("{}", p.display()),
            None => bail!("there is no settings folder for this account"),
        },
        ConfigCmd::Set { name, value } => {
            set(&mut s, &name, &value)?;
            s.save()?;
            println!("{} {name} = {value}", volt("SAVED"));
        }
        ConfigCmd::Deny { name } => {
            let name = name.trim();
            ensure!(!name.is_empty(), "name an app, a window title or a site");
            if !s.deny.iter().any(|d| d.eq_ignore_ascii_case(name)) {
                s.deny.push(name.into());
                s.save()?;
            }
            println!("{} Wingmode never sees or touches {name}", volt("SAVED"));
        }
        ConfigCmd::Allow { name } => {
            let before = s.deny.len();
            s.deny.retain(|d| !d.eq_ignore_ascii_case(name.trim()));
            if s.deny.len() == before {
                println!("{}", muted(&format!("{name} was not on the list")));
            } else {
                s.save()?;
                println!("{} {name} is off the list", volt("SAVED"));
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_by_name() {
        let mut s = Settings::default();
        set(&mut s, "provider", "Google").unwrap();
        set(&mut s, "model", "gemini-4-carbon").unwrap();
        set(&mut s, "max_steps", "12").unwrap();
        set(&mut s, "budget", "$0.25").unwrap();
        set(&mut s, "ask-always", "on").unwrap();
        set(&mut s, "animations", "Off").unwrap();
        assert_eq!(s.animations, "off");
        set(&mut s, "island-notch", "on").unwrap();
        assert!(s.island_notch);
        set(&mut s, "model-wait", "300").unwrap();
        assert_eq!(s.model_wait_secs, 300);
        set(&mut s, "model-wait", "Auto").unwrap();
        assert_eq!(s.model_wait(), None);
        assert_eq!(
            (s.provider.as_str(), s.model()),
            ("gemini", Some("gemini-4-carbon"))
        );
        assert_eq!(
            (s.max_steps, s.budget(), s.ask_always),
            (12, Some(0.25), true)
        );
        set(&mut s, "model", "default").unwrap();
        assert_eq!(s.model(), None);

        for (name, bad) in [
            ("provider", "nobody"),
            ("max-steps", "0"),
            ("max-steps", "9999"),
            ("budget", "-1"),
            ("budget", "nan"),
            ("sees", "everything"),
            ("reflex", "maybe"),
            ("model-wait", "2"),
            ("model-wait", "long"),
            ("animations", "sometimes"),
            ("local-url", "localhost:1234"),
            ("nope", "1"),
        ] {
            let before = s.clone();
            assert!(set(&mut s, name, bad).is_err(), "{name} = {bad}");
            assert_eq!(s, before);
        }
    }
}
