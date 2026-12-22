//! What the app noticed while it ran, in a file: it has no console, and a crash should leave
//! something to send with a bug report.

use std::fs::{File, OpenOptions};
use std::sync::Mutex;

use wingmode_config::paths;

/// Past this size the file starts over, with one old one kept.
const MAX_BYTES: u64 = 1 << 20;

fn open() -> Option<File> {
    let path = paths::app_log()?;
    std::fs::create_dir_all(path.parent()?).ok()?;
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > MAX_BYTES) {
        let _ = std::fs::rename(&path, path.with_extension("old.log"));
    }
    OpenOptions::new().create(true).append(true).open(path).ok()
}

/// Sends the log to the file, or to the console in a debug build. `WINGMODE_LOG=debug` says
/// more.
pub fn start() {
    let filter = tracing_subscriber::EnvFilter::try_from_env("WINGMODE_LOG")
        .unwrap_or_else(|_| "wingmode=info,warn".into());
    let log = tracing_subscriber::fmt().with_env_filter(filter);
    match open() {
        Some(file) if !cfg!(debug_assertions) => {
            log.with_ansi(false).with_writer(Mutex::new(file)).init();
        }
        _ => log.with_writer(std::io::stderr).init(),
    }
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| {
        let at = p.location().map(ToString::to_string).unwrap_or_default();
        let what = p.payload_as_str().unwrap_or("a panic without words");
        tracing::error!(version = env!("CARGO_PKG_VERSION"), at, "crashed: {what}");
        before(p);
    }));
}
