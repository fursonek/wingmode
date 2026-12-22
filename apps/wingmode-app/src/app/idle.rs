//! Between flights: whether a new task can start, the tray's commands, a taken shortcut.

use std::sync::atomic::Ordering;

use super::WingmodeApp;
use super::settings::Tab;
use crate::tray::{self, TrayCmd};

impl WingmodeApp {
    /// Another app owns the shortcut: says so once, since pressing it does nothing.
    pub(super) fn tell_keys_taken(&mut self) {
        if self.told_keys || self.quiet || !self.shortcut.tried.load(Ordering::SeqCst) {
            return;
        }
        self.told_keys = self.shortcut.registered.load(Ordering::SeqCst)
            || tray::notify(
                &format!("{} is taken", self.shortcut.label()),
                "Another app uses this shortcut. Pick a different one in Settings, App.",
            );
    }

    /// Ready for a new task: nothing is running, nothing waits for an answer.
    pub(super) fn idle_mode(&self) -> bool {
        self.hold.is_none() && !self.flying() && !self.voice.busy()
    }

    pub(super) fn tray_commands(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.tray else { return };
        let commands: Vec<TrayCmd> = rx.try_iter().collect();
        let now = ctx.input(|i| i.time);
        for c in commands {
            match c {
                TrayCmd::Open => self.open_typing(),
                TrayCmd::Flights => self.open_page(Tab::Flights, now),
                TrayCmd::Settings => self.open_settings(now),
                TrayCmd::Stop => self.stop_flight(),
            }
        }
    }
}
