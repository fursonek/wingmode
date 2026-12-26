//! The settings and the service they lead to: saving, following changes made by the command
//! line, the key and its test.

use std::sync::Arc;
use std::time::SystemTime;

use wingmode_config::{Secret, Settings, mask, paths};
use wingmode_mcp::client::Toolbox;
use wingmode_models::{KeyFrom, Setup, catalog};

use super::WingmodeApp;
use crate::shortcut::Keys;
use crate::work::Pending;

/// When the settings file was last written.
pub(super) fn written_at() -> Option<SystemTime> {
    std::fs::metadata(paths::settings_file()?)
        .and_then(|m| m.modified())
        .ok()
}

impl WingmodeApp {
    /// The chosen service, as people call it.
    pub(super) fn service(&self) -> &str {
        match &self.setup {
            Ok(s) => &s.name,
            Err(_) => catalog::provider(&self.settings.provider).name,
        }
    }

    /// A key is there, or none is needed.
    pub(super) fn has_key(&self) -> bool {
        match &self.setup {
            Ok(s) => s.is_ready() || (s.is_claude() && self.signed_in == Some(true)),
            Err(_) => false,
        }
    }

    /// Writes the settings down and works out the service again.
    pub(super) fn save_settings(&mut self) {
        if !self.demo {
            self.page.error = self.settings.save().err().map(|e| e.to_string());
            self.settings_at = written_at();
        }
        self.setup = Setup::new(&self.settings);
        self.speech
            .set_bangla_style(self.settings.bangla_voice_style);
        self.follow_tools();
    }

    /// Starts and ends MCP servers as the settings say. They start before the first flight asks:
    /// `npx` takes its time.
    pub(super) fn follow_tools(&mut self) {
        if self.demo || (self.toolbox.is_none() && self.settings.mcp_servers.is_empty()) {
            return;
        }
        if self.toolbox.is_none() {
            let ctx = self.ctx.clone();
            match Toolbox::new(move || ctx.request_repaint()) {
                Ok(t) => self.toolbox = Some(Arc::new(t)),
                Err(e) => tracing::error!("no thread for the MCP servers: {e}"),
            }
        }
        if let Some(t) = &self.toolbox {
            t.set(&self.settings.mcp_servers, self.settings.local_only);
        }
    }

    /// Takes over what `wingmode config` changed meanwhile. The never-touch list above all must
    /// count from the next flight on.
    pub(super) fn sync_settings(&mut self) {
        if self.demo || written_at() == self.settings_at {
            return;
        }
        self.settings = Settings::load();
        self.settings.live &= !self.preview_only;
        self.settings_at = written_at();
        self.setup = Setup::new(&self.settings);
        self.speech
            .set_bangla_style(self.settings.bangla_voice_style);
        self.follow_tools();
        let keys = Keys::from_settings(&self.settings.shortcut);
        if keys != self.shortcut.keys() {
            self.shortcut.switch_to(keys);
        }
    }

    /// Claude without a key may still have an `ant auth login` profile: finds out.
    pub(super) fn check_sign_in(&mut self, ctx: &egui::Context) {
        if let Ok(s) = &self.setup
            && s.is_claude()
            && s.key_from == KeyFrom::Nowhere
            && self.signed_in.is_none()
            && self.signing.is_none()
        {
            let s = s.clone();
            self.signing = Some(Pending::ask(ctx, move || async move {
                s.connect()?.check_credentials().await
            }));
        }
    }

    pub(super) fn poll_sign_in(&mut self) {
        if let Some(r) = self.signing.as_ref().and_then(Pending::take) {
            self.signing = None;
            self.signed_in = Some(r.is_ok());
        }
    }

    pub(super) fn forget_key_input(&mut self) {
        self.key_input.clear();
        self.key_note = None;
        self.key_test = None;
    }

    /// Where the chosen service's key is kept. Each has its own: an OpenAI key is never sent
    /// to Gemini, OpenRouter or a local server someone typed the address of.
    pub(super) fn secret(&self) -> Secret {
        Secret::from_word(catalog::provider(&self.settings.provider).id).unwrap_or(Secret::Claude)
    }

    pub(super) fn save_key(&mut self, ctx: &egui::Context) {
        let k = self.key_input.trim().to_string();
        if k.is_empty() || self.demo {
            return;
        }
        match self.secret().set(&k) {
            Ok(()) => {
                self.key_input.clear();
                self.setup = Setup::new(&self.settings);
                self.refresh_models();
                self.test_key(ctx);
                self.key_note = Some((
                    format!(
                        "Saved in Windows Credential Manager · {}. Checking it…",
                        mask(&k)
                    ),
                    false,
                ));
            }
            Err(e) => self.key_note = Some((e.to_string(), true)),
        }
    }

    pub(super) fn test_key(&mut self, ctx: &egui::Context) {
        let setup = match &self.setup {
            Ok(s) => s.clone(),
            Err(e) => {
                self.key_note = Some((e.to_string(), true));
                return;
            }
        };
        self.key_note = Some((format!("Asking {}…", setup.name), false));
        self.key_test = Some(Pending::ask(ctx, move || async move {
            let provider = setup.connect()?;
            provider.test_key().await?;
            Ok(provider.model().to_string())
        }));
    }

    pub(super) fn poll_key_test(&mut self) {
        let Some(done) = self.key_test.as_ref().and_then(Pending::take) else {
            return;
        };
        self.key_test = None;
        self.key_note = Some(match done {
            Ok(model) => (format!("Works with {}.", catalog::name_of(&model)), false),
            Err(e) => (e.to_string(), true),
        });
    }

    pub(super) fn remove_key(&mut self) {
        if self.demo {
            return;
        }
        match self.secret().delete() {
            Ok(_) => {
                self.setup = Setup::new(&self.settings);
                self.refresh_models();
                self.key_note =
                    Some(("Key removed from Windows Credential Manager.".into(), false));
            }
            Err(e) => self.key_note = Some((e.to_string(), true)),
        }
    }
}
