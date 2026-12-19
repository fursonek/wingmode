//! `wingmode snapshot`: print the accessibility tree the planner would see.

use std::process::ExitCode;
use std::time::Duration;

use crate::term::muted;

#[cfg(windows)]
pub fn run(
    window: Option<String>,
    after: f64,
    budget_ms: u64,
    json: bool,
) -> anyhow::Result<ExitCode> {
    use wingmode_core::UiTree;

    if after > 0.0 {
        std::thread::sleep(Duration::from_secs_f64(after));
    }
    let budget = Duration::from_millis(budget_ms);
    let mut tree = wingmode_a11y::UiaTree::new()?;
    let snap = match window {
        Some(q) => {
            let Some((hwnd, _)) = wingmode_a11y::find_window(&q) else {
                anyhow::bail!("no visible window title contains \"{q}\"");
            };
            tree.snapshot_window(hwnd, budget)?
        }
        None => tree.snapshot(budget)?,
    };
    if json {
        println!("{}", serde_json::to_string_pretty(&snap)?);
    } else {
        print!("{}", snap.compact());
        println!(
            "{}",
            muted(&format!(
                "{} elements · {} ms · {}",
                snap.elements.len(),
                snap.took_ms,
                if snap.is_rich() {
                    "rich: Wingmode flies by element ids, no screenshot"
                } else {
                    "thin: Wingmode uses a screenshot"
                }
            ))
        );
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(not(windows))]
pub fn run(_: Option<String>, _: f64, _: u64, _: bool) -> anyhow::Result<ExitCode> {
    let _ = (Duration::ZERO, muted(""));
    anyhow::bail!("accessibility snapshots run on Windows for now")
}
