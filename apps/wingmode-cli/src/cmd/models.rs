//! `wingmode models`: what there is to fly with, and what it costs.

use std::process::ExitCode;

use wingmode_config::Settings;
use wingmode_core::Price;
use wingmode_models::local::{self, Found};
use wingmode_models::{AnyProvider, PROVIDERS, Served, Setup, answering, catalog};

use crate::term::{danger, ice, muted, volt};

fn cost(price: Option<Price>) -> String {
    match price {
        Some(p) => format!("${:.2} in · ${:.2} out per 1M tokens", p.input, p.output),
        None => "free, runs on your computer".into(),
    }
}

pub fn run() -> anyhow::Result<ExitCode> {
    let settings = Settings::load();
    let mut active = Setup::new(&settings)?;
    let local = Settings {
        provider: "local".into(),
        ..settings
    };
    let installed = installed(&local);
    // A server that runs one model answers with that one, whatever it is asked for.
    if active.is_local()
        && !catalog::is_ollama(&active.base_url)
        && let Ok((_, models)) = &installed
    {
        active.model = answering(models, &active.model).to_string();
    }
    let mark = |id: &str| {
        if active.model == id {
            volt("●")
        } else {
            " ".into()
        }
    };
    for p in &PROVIDERS {
        println!("{}  {}", ice(p.name), muted(p.id));
        for m in p.models {
            let mark = if active.provider.is_some_and(|a| a.id == p.id) {
                mark(m.id)
            } else {
                " ".into()
            };
            println!(
                "  {mark} {:<30} {:<26} {}",
                m.id,
                m.note,
                muted(&if p.id == "claude-code" {
                    "in your Claude plan".into()
                } else {
                    cost(m.price)
                })
            );
        }
    }

    let known = active
        .provider
        .is_some_and(|p| p.model(&active.model).is_some());
    if !known {
        println!("{}  {}", ice(&active.name), muted("your own choice"));
        println!("  {} {}", volt("●"), active.model);
    }

    println!();
    match installed {
        Ok((host, models)) if models.is_empty() => println!(
            "{}",
            muted(&format!("The local server at {host} has no models yet."))
        ),
        Ok((host, models)) => {
            println!("{}", ice(&format!("Installed on {host}")));
            for m in models {
                let note = match (&m.alias_of, m.sees) {
                    (Some(real), _) => format!("another name of {real}"),
                    (None, Some(false)) => "text only: it cannot see your screen".into(),
                    _ => String::new(),
                };
                let mark = if active.is_local() {
                    mark(&m.id)
                } else {
                    " ".into()
                };
                println!("  {mark} {:<30} {}", m.id, muted(&note));
            }
        }
        Err(e) => println!("{}", muted(&format!("No local model server: {e}"))),
    }
    for f in others(&local)? {
        println!(
            "{} {}",
            ice(&format!("Also running at {}", f.url)),
            muted(&format!(
                "{} · to use it: wingmode config set local-url {}",
                f.offers(),
                f.url
            ))
        );
    }
    println!(
        "\n{}",
        muted("Pick one:  wingmode config set provider gemini   wingmode config set model <id>")
    );
    if settings_need_key(&active) {
        println!(
            "{}",
            danger(&format!(
                "{} has no key yet: wingmode key set …",
                active.name
            ))
        );
    }
    Ok(ExitCode::SUCCESS)
}

/// The other model servers on this computer.
fn others(settings: &Settings) -> anyhow::Result<Vec<Found>> {
    let known = Setup::new(settings)?.base_url;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    Ok(rt.block_on(local::find(&known)))
}

fn settings_need_key(s: &Setup) -> bool {
    !s.is_ready() && !s.is_claude()
}

/// The host of the local server and the models it has.
fn installed(settings: &Settings) -> anyhow::Result<(String, Vec<Served>)> {
    let setup = Setup::new(settings)?;
    let AnyProvider::OpenAiCompat(p) = setup.connect()? else {
        anyhow::bail!("WINGMODE_PROVIDER picks another provider");
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    Ok((setup.host(), rt.block_on(p.list_models())?))
}
