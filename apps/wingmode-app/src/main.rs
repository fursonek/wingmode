//! Wingmode for the desktop. Press Ctrl+Space and say what to do: the Island at the top of the
//! screen listens, shows the flight and asks before anything permanent.

// No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod flight;
#[cfg(windows)]
mod logfile;
#[cfg(any(windows, test))]
mod model;
#[cfg(windows)]
mod shell;
#[cfg(windows)]
mod shortcut;
#[cfg(windows)]
mod speak;
#[cfg(windows)]
mod style;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
mod widgets;
#[cfg(windows)]
mod win;
#[cfg(windows)]
mod work;

#[cfg(windows)]
fn main() -> Result<(), winit::error::EventLoopError> {
    logfile::start();
    let launch = match app::Launch::from_args(std::env::args().skip(1)) {
        Ok(launch) => launch,
        Err(words) => {
            // The app has no terminal to say it in.
            win::tell(&words);
            return Ok(());
        }
    };
    if launch.no_autostart {
        // The installer asks for this when it removes Wingmode.
        if let Err(e) = tray::set_autostart(false) {
            tracing::warn!("{e}");
        }
        return Ok(());
    }
    // One Wingmode per session: a second launch shows the first and leaves.
    if !launch.quiet() && !tray::claim_single_instance() {
        return Ok(());
    }
    let icon = wingmode_overlay::mark::app_icon(64);
    let options = shell::Options {
        title: "Wingmode",
        size: app::SIZE,
        icon: (wingmode_overlay::mark::to_rgba(&icon), 64),
    };
    shell::run(options, |s| app::WingmodeApp::new(s, launch))
}

#[cfg(not(windows))]
fn main() {
    eprintln!("The Wingmode app runs on Windows for now. The CLI builds everywhere.");
}
