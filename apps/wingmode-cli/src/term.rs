//! Terminal output in the brand's HUD style. Colour only on a terminal and without NO_COLOR.

use std::io::IsTerminal;
use std::sync::OnceLock;

use wingmode_core::escape_untrusted_text;

fn color() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none())
}

fn paint(rgb: (u8, u8, u8), s: &str) -> String {
    if color() {
        format!("\x1b[38;2;{};{};{}m{s}\x1b[0m", rgb.0, rgb.1, rgb.2)
    } else {
        s.to_string()
    }
}

pub fn volt(s: &str) -> String {
    paint((200, 255, 61), s)
}
pub fn ice(s: &str) -> String {
    paint((168, 216, 255), s)
}
pub fn muted(s: &str) -> String {
    paint((139, 149, 167), s)
}
pub fn danger(s: &str) -> String {
    paint((255, 107, 74), s)
}

/// Text from a model or a screen: safe to print, with its own lines, each after `indent`.
pub fn text(s: &str, indent: &str) -> String {
    let lines: Vec<String> = s
        .trim()
        .lines()
        .map(|l| {
            format!("{indent}{}", escape_untrusted_text(l))
                .trim_end()
                .to_string()
        })
        .collect();
    lines.join("\n")
}

pub fn error(msg: &str) {
    eprintln!("{} {msg}", danger("error:"));
}

/// p50 and p95 of a sample in milliseconds.
pub fn percentiles(samples: &mut [f64]) -> (f64, f64) {
    if samples.is_empty() {
        return (f64::NAN, f64::NAN);
    }
    samples.sort_by(|a, b| a.total_cmp(b));
    let at = |p: f64| samples[((p / 100.0) * (samples.len() - 1) as f64).round() as usize];
    (at(50.0), at(95.0))
}
