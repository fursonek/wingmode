//! `wingmode key`: keep provider API keys in Windows Credential Manager.

use std::io::IsTerminal as _;
use std::process::ExitCode;

use clap::Subcommand;
use wingmode_config::{Secret, mask, read_hidden_line};

use crate::term::{muted, volt};

#[derive(Subcommand)]
pub enum KeyCmd {
    /// Store a key. You are asked for it; typing is not shown. Piped input also works.
    Set {
        /// claude, openai, gemini, openrouter or local
        provider: String,
    },
    /// Show which keys are stored (masked).
    Show,
    /// Remove a stored key.
    Delete {
        /// claude, openai, gemini, openrouter or local
        provider: String,
    },
}

fn secret(word: &str) -> anyhow::Result<Secret> {
    Secret::from_word(word).ok_or_else(|| {
        let names: Vec<&str> = Secret::ALL.iter().map(|s| s.name()).collect();
        anyhow::anyhow!("unknown provider `{word}`: use one of {}", names.join(", "))
    })
}

pub fn run(what: KeyCmd) -> anyhow::Result<ExitCode> {
    match what {
        KeyCmd::Set { provider } => {
            let s = secret(&provider)?;
            if std::io::stdin().is_terminal() {
                eprint!("Paste the {} key, then press Enter: ", s.name());
            }
            let key = read_hidden_line()?;
            if std::io::stdin().is_terminal() {
                eprintln!();
            }
            s.set(&key)?;
            println!(
                "{} {} key stored in Windows Credential Manager as wingmode:{}  {}",
                volt("SAVED"),
                s.name(),
                s.name(),
                muted(&mask(&key))
            );
        }
        KeyCmd::Show => {
            for s in Secret::ALL {
                match s.get()? {
                    Some(k) => println!("  {:<10} {}", s.name(), mask(&k)),
                    None => println!("  {:<10} {}", s.name(), muted("not stored")),
                }
            }
        }
        KeyCmd::Delete { provider } => {
            let s = secret(&provider)?;
            if s.delete()? {
                println!("{} {} key removed", volt("DELETED"), s.name());
            } else {
                println!("{}", muted(&format!("no {} key was stored", s.name())));
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}
