//! `wingmode doctor`: is this computer ready to fly, and where does data go.

use std::process::ExitCode;

use wingmode_config::Settings;
use wingmode_doctor::{State, checks, human_size, leaves, stays};
use wingmode_models::Setup;

use crate::term::{danger, ice, muted, volt};

fn row(label: &str, value: &str) {
    println!("  {}  {value}", muted(&format!("{label:<14}")));
}

pub fn run(only_privacy: bool, online: bool) -> anyhow::Result<ExitCode> {
    println!(
        "{} {}",
        volt("WINGMODE"),
        muted(concat!("doctor · v", env!("CARGO_PKG_VERSION")))
    );
    let settings = Settings::load();
    let setup = Setup::new(&settings);
    let mut ok = true;
    if !only_privacy {
        for c in checks(&setup, online) {
            let mark = match c.state {
                State::Good => volt("ok  "),
                State::Note => ice("note"),
                State::Bad => {
                    ok = false;
                    danger("fix ")
                }
            };
            println!(
                "  {mark}  {}  {}",
                muted(&format!("{:<14}", c.name)),
                c.text
            );
        }
        #[cfg(windows)]
        monitors();
        if !online {
            println!(
                "  {}",
                muted("add --online to ask the model service whether the key works")
            );
        }
        println!();
    }
    println!("{}", ice("LEAVES THIS COMPUTER"));
    for (name, text) in leaves(&settings, &setup) {
        row(name, &text);
    }
    println!("{}", ice("STAYS ON THIS COMPUTER"));
    for k in stays(&settings) {
        match k.path {
            Some(p) => {
                row(k.name, &format!("{} ({})", k.what, human_size(k.bytes)));
                row("", &muted(&p.display().to_string()));
            }
            None => row(k.name, &k.what),
        }
    }
    Ok(if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

/// The numbers that `--monitor` takes.
#[cfg(windows)]
fn monitors() {
    let Ok(mons) = wingmode_capture::monitors() else {
        return;
    };
    for m in mons {
        let b = m.bounds;
        println!(
            "        {}  {}  {}x{} at {},{}{}",
            ice(&format!("--monitor {}", m.id.0)),
            m.name,
            b.w,
            b.h,
            b.x,
            b.y,
            if m.primary { "  primary" } else { "" }
        );
    }
}
