//! Settings kept between runs in `settings.json`, shared by the app and the command line. API
//! keys are not here: they live in the operating system's credential store.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::mcp::{McpServers, server_name};
use crate::paths;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// `claude`, `openai`, `gemini`, `openrouter`, `freellmapi` or `local`.
    pub provider: String,
    /// The model picked for each provider. One that is not here uses its default.
    pub models: BTreeMap<String, String>,
    /// The address of a FreeLLMAPI router; empty means `http://127.0.0.1:31415/v1`.
    pub freellmapi_url: String,
    /// The address of a local model server; empty means Ollama's.
    pub local_url: String,
    /// How long the model thinks: `low`, `medium` or `high`.
    pub effort: String,
    /// Refuse any model that is not on this computer or the home network.
    pub local_only: bool,
    /// How many seconds to wait for the model's answer; 0 goes by the kind of service.
    pub model_wait_secs: u32,

    /// `false`: plan one step and show it, touching nothing.
    pub live: bool,
    pub max_steps: u32,
    /// What the model is shown: `auto`, `pixels` (screenshots only) or `both`.
    pub sees: String,
    /// Simple requests ("scroll down", "click Save") run without asking the model.
    pub reflex: bool,

    /// Apps, window titles and sites Wingmode never sees and never touches.
    pub deny: Vec<String>,
    /// Every click and key press waits for the person's OK.
    pub ask_always: bool,
    /// Stop a flight that has cost this much, in US dollars; 0 means no limit.
    pub budget_usd: f64,

    /// MCP servers whose tools flights may use, by name.
    #[serde(alias = "mcpServers", skip_serializing_if = "McpServers::is_empty")]
    pub mcp_servers: McpServers,

    /// Keep a detailed trace of the last flights on this computer: prompts, replies and the
    /// screenshots sent.
    pub traces: bool,

    /// Shows the bar and talks, such as `ctrl+space`.
    pub shortcut: String,
    /// Whether things slide, fade and breathe: `system` (as Windows says), `on` or `off`.
    pub animations: String,
    /// The three-step welcome has been seen.
    pub onboarded: bool,

    /// Voice: when the person stops talking, write it down and fly it, no Enter needed.
    pub voice_send: bool,
    /// The speech to text model: `parakeet` (25 European languages) or `bangla` (Bangla + EN).
    pub voice_model: String,
    /// When using the Bangla model, prefer Bangla (+ mixed English) over Hindi/similar scripts.
    pub prefer_bangla: bool,
    /// Wingmode says its questions and results out loud, on this computer.
    pub speak: bool,
    /// Which of the natural voice's speakers (0-9).
    pub voice_speaker: i32,
    /// Which Bengali voice (0 = female, 1 = male).
    pub bangla_voice_style: i32,
    /// After a spoken task, the microphone stays open a few seconds for a follow-up.
    pub follow_up: bool,
}

/// The most steps a flight may be given.
pub const MAX_STEPS: u32 = 100;
/// The shortest and the longest wait for an answer that can be set, in seconds.
pub const WAIT_SECS: std::ops::RangeInclusive<u32> = 5..=3600;
pub const DEFAULT_SHORTCUT: &str = "ctrl+space";

impl Default for Settings {
    fn default() -> Self {
        Self {
            provider: "claude".into(),
            models: BTreeMap::new(),
            freellmapi_url: String::new(),
            local_url: String::new(),
            effort: "low".into(),
            local_only: false,
            model_wait_secs: 0,
            live: false,
            max_steps: 40,
            sees: "auto".into(),
            reflex: true,
            deny: Vec::new(),
            ask_always: false,
            budget_usd: 1.0,
            mcp_servers: McpServers::new(),
            traces: true,
            shortcut: DEFAULT_SHORTCUT.into(),
            animations: "system".into(),
            onboarded: false,
            voice_send: true,
            voice_model: "parakeet".into(),
            prefer_bangla: true,
            speak: true,
            voice_speaker: 6,
            bangla_voice_style: 0,
            follow_up: true,
        }
    }
}

/// Names from before settings were shared with the command line.
#[derive(Deserialize, Default)]
#[serde(default)]
struct Old {
    /// Claude's model.
    model: String,
    /// The other providers' model, whichever was active.
    custom_model: String,
    custom_base_url: String,
}

impl Settings {
    /// The saved settings, or the defaults. A file that cannot be read is kept beside the new
    /// one as `settings.json.bad`, so nothing the person set is lost for good.
    pub fn load() -> Self {
        paths::settings_file().map_or_else(Self::default, |p| Self::load_from(&p))
    }

    fn load_from(path: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        Self::parse(&text).unwrap_or_else(|e| {
            tracing::warn!("settings.json cannot be read, starting from the defaults: {e}");
            let _ = std::fs::rename(path, path.with_extension("json.bad"));
            Self::default()
        })
    }

    fn parse(text: &str) -> serde_json::Result<Self> {
        // Editors on Windows may put a byte order mark at the start.
        let text = text.trim_start_matches('\u{feff}');
        let mut s: Self = serde_json::from_str(text)?;
        let old: Old = serde_json::from_str(text).unwrap_or_default();
        if !old.model.is_empty() {
            s.models.entry("claude".into()).or_insert(old.model);
        }
        if !old.custom_model.trim().is_empty() && s.provider != "claude" {
            s.models
                .entry(s.provider.clone())
                .or_insert_with(|| old.custom_model.trim().into());
        }
        if s.local_url.is_empty() {
            s.local_url = old.custom_base_url.trim().into();
        }
        s.tidy();
        Ok(s)
    }

    /// Brings hand-edited values back into range.
    fn tidy(&mut self) {
        self.max_steps = self.max_steps.clamp(1, MAX_STEPS);
        if !self.budget_usd.is_finite() || self.budget_usd < 0.0 {
            self.budget_usd = Self::default().budget_usd;
        }
        if self.model_wait_secs > 0 {
            self.model_wait_secs = self
                .model_wait_secs
                .clamp(*WAIT_SECS.start(), *WAIT_SECS.end());
        }
        self.deny.retain(|d| !d.trim().is_empty());
        self.mcp_servers = std::mem::take(&mut self.mcp_servers)
            .into_iter()
            .map(|(n, s)| (server_name(&n), s))
            .collect();
        if self.shortcut.trim().is_empty() {
            self.shortcut = DEFAULT_SHORTCUT.into();
        }
        self.bangla_voice_style = self.bangla_voice_style.clamp(0, 1);
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = paths::settings_file()
            .ok_or_else(|| std::io::Error::other("there is no folder for settings"))?;
        self.save_to(&path)
    }

    fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let json = serde_json::to_string_pretty(self)?;
        // Whole or not at all: a crash half way must not leave half a file.
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, json)
            .and_then(|()| std::fs::rename(&tmp, path))
            .inspect_err(|_| {
                let _ = std::fs::remove_file(&tmp);
            })
    }

    /// The model picked for the active provider, if one was picked.
    pub fn model(&self) -> Option<&str> {
        self.models
            .get(&self.provider)
            .map(|m| m.trim())
            .filter(|m| !m.is_empty())
    }

    pub fn set_model(&mut self, id: &str) {
        if id.trim().is_empty() {
            self.models.remove(&self.provider);
        } else {
            self.models.insert(self.provider.clone(), id.trim().into());
        }
    }

    /// The spending limit for one flight, if there is one.
    pub fn budget(&self) -> Option<f64> {
        (self.budget_usd > 0.0).then_some(self.budget_usd)
    }

    /// How long to wait for the model, if the person has set it.
    pub fn model_wait(&self) -> Option<Duration> {
        (self.model_wait_secs > 0).then(|| Duration::from_secs(self.model_wait_secs.into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_fields_keep_defaults() {
        let s = Settings::parse(r#"{"live": true, "extra": 1}"#).unwrap();
        assert!(s.live);
        assert_eq!(s.provider, "claude");
        assert_eq!(s.model(), None);
        assert_eq!(s.max_steps, 40);
    }

    #[test]
    fn settings_from_before_are_kept() {
        let s = Settings::parse(
            r#"{"provider":"local","model":"claude-opus-5-5","custom_model":" llava ","custom_base_url":"http://127.0.0.1:8080/v1","max_steps":25}"#,
        )
        .unwrap();
        assert_eq!(s.model(), Some("llava"));
        assert_eq!(s.models["claude"], "claude-opus-5-5");
        assert_eq!(s.local_url, "http://127.0.0.1:8080/v1");
        assert_eq!(s.max_steps, 25);
    }

    #[test]
    fn values_out_of_range_come_back() {
        let s = Settings::parse(
            r#"{"max_steps":0,"budget_usd":-4,"deny":["", "Signal"],"shortcut":" "}"#,
        )
        .unwrap();
        assert_eq!(s.max_steps, 1);
        assert_eq!(s.budget_usd, 1.0);
        assert_eq!(s.deny, ["Signal"]);
        assert_eq!(s.shortcut, DEFAULT_SHORTCUT);
        assert_eq!(s.budget(), Some(1.0));
        assert_eq!(s.model_wait(), None);
        for (secs, waits) in [(1, 5), (300, 300), (999_999, 3600)] {
            let s = Settings::parse(&format!(r#"{{"model_wait_secs":{secs}}}"#)).unwrap();
            assert_eq!(s.model_wait(), Some(Duration::from_secs(waits)));
        }
    }

    #[test]
    fn a_broken_file_is_set_aside() {
        let dir = std::env::temp_dir().join(format!("wingmode-settings-{}", std::process::id()));
        let path = dir.join("settings.json");
        let mut s = Settings {
            live: true,
            ..Settings::default()
        };
        s.set_model("my-model");
        s.save_to(&path).unwrap();
        assert_eq!(Settings::load_from(&path), s);
        std::fs::write(&path, "{ not json").unwrap();
        assert_eq!(Settings::load_from(&path), Settings::default());
        assert!(path.with_extension("json.bad").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
