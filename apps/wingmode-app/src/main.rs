//! Wingmode for the desktop. Ctrl+Space opens a command bar over whatever is on screen; tell it
//! what to do, watch the flight log, answer the review card before anything permanent.

// No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod flight;
#[cfg(any(windows, test))]
mod model;
mod settings;
#[cfg(windows)]
mod style;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
mod widgets;
#[cfg(windows)]
mod win;

#[cfg(windows)]
fn main() -> eframe::Result {
    use eframe::egui;

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("WINGMODE_LOG")
                .unwrap_or_else(|_| "wingmode=info,warn".into()),
        )
        .with_writer(std::io::stderr)
        .init();

    let launch = app::Launch::from_args();
    // One Wingmode per session: a second launch shows the first and leaves.
    if !launch.quiet() && !tray::claim_single_instance() {
        return Ok(());
    }
    let icon = {
        let pm = wingmode_overlay::mark::app_icon(64);
        egui::IconData {
            rgba: wingmode_overlay::mark::to_rgba(&pm),
            width: 64,
            height: 64,
        }
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Wingmode")
            .with_app_id("wingmode")
            .with_icon(icon)
            .with_inner_size([app::WIDTH, app::BAR_HEIGHT])
            .with_resizable(false)
            .with_decorations(false)
            .with_always_on_top()
            .with_taskbar(true)
            .with_active(!launch.quiet() && !launch.background),
        ..Default::default()
    };
    eframe::run_native(
        "Wingmode",
        options,
        Box::new(|cc| Ok(Box::new(app::WingmodeApp::new(cc, launch)))),
    )
}

#[cfg(not(windows))]
fn main() {
    let _ = settings::Settings::default();
    eprintln!("The Wingmode app runs on Windows for now. The CLI builds everywhere.");
}
