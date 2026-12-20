//! Settings kept between runs in `%APPDATA%\Wingmode\settings.json`. API keys are not here:
//! they live in Windows Credential Manager.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// A model the app offers, with its price for the cost readout.
pub struct ModelChoice {
    pub id: &'static str,
    pub label: &'static str,
    /// The name alone, as in "Claude Haiku 5.5".
    pub short: &'static str,
    /// Its segment in the settings switch.
    pub seg: &'static str,
    /// US dollars per million input and output tokens.
    pub price: (f64, f64),
}

pub const MODELS: [ModelChoice; 3] = [
    ModelChoice {
        id: "claude-haiku-5-5",
        label: "Claude Haiku 5.5 · fastest",
        short: "Claude Haiku 5.5",
        seg: "HAIKU",
        price: (0.10, 0.50),
    },
    ModelChoice {
        id: "claude-sonnet-5-5",
        label: "Claude Sonnet 5.5 · balanced",
        short: "Claude Sonnet 5.5",
        seg: "SONNET",
        price: (2.0, 10.0),
    },
    ModelChoice {
        id: "claude-opus-5-5",
        label: "Claude Opus 5.5 · most capable",
        short: "Claude Opus 5.5",
        seg: "OPUS",
        price: (4.0, 20.0),
    },
];

/// A model provider supported in the app's settings.
pub struct ProviderChoice {
    pub id: &'static str,
    pub label: &'static str,
    pub seg: &'static str,
    pub base_url: &'static str,
    pub default_model: &'static str,
    pub needs_key: bool,
    pub key_hint: &'static str,
}

pub const PROVIDERS: [ProviderChoice; 5] = [
    ProviderChoice {
        id: "claude",
        label: "Claude",
        seg: "CLAUDE",
        base_url: "",
        default_model: "claude-haiku-5-5",
        needs_key: true,
        key_hint: "Paste your key from platform.claude.com",
    },
    ProviderChoice {
        id: "openai",
        label: "OpenAI",
        seg: "OPENAI",
        base_url: "https://api.openai.com/v1",
        default_model: "gpt-4.1-mini",
        needs_key: true,
        key_hint: "Paste your key from platform.openai.com",
    },
    ProviderChoice {
        id: "gemini",
        label: "Gemini",
        seg: "GEMINI",
        base_url: "https://generativelanguage.googleapis.com/v1beta/openai",
        default_model: "gemini-2.5-flash",
        needs_key: true,
        key_hint: "Paste your key from aistudio.google.com",
    },
    ProviderChoice {
        id: "openrouter",
        label: "OpenRouter",
        seg: "OPENROUTER",
        base_url: "https://openrouter.ai/api/v1",
        default_model: "anthropic/claude-haiku-4.5",
        needs_key: true,
        key_hint: "Paste your key from openrouter.ai/keys",
    },
    ProviderChoice {
        id: "local",
        label: "Local (Ollama)",
        seg: "LOCAL",
        base_url: "http://localhost:11434/v1",
        default_model: "qwen2.5vl:7b",
        needs_key: false,
        key_hint: "Optional for local servers (localhost)",
    },
];

pub const EFFORTS: [&str; 3] = ["low", "medium", "high"];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// Active provider id (`claude`, `openai`, `gemini`, `openrouter`, `local`).
    pub provider: String,
    pub model: String,
    /// Optional model id override for OpenAI-compatible providers.
    pub custom_model: String,
    /// Optional base URL override for local/custom OpenAI-compatible servers.
    pub custom_base_url: String,
    pub effort: String,
    /// `false`: plan one step and show it, touching nothing.
    pub live: bool,
    pub max_steps: u32,
    /// What the model is shown: `auto`, `pixels` (screenshots only) or `both`.
    pub sees: String,
    /// Simple requests ("scroll down", "click Save") run without asking the model.
    pub reflex: bool,
    /// The three-step welcome has been seen.
    pub onboarded: bool,
    /// Voice: when the person stops talking, write it down and fly it, no Enter needed.
    pub voice_send: bool,
}

/// The choices for [`Settings::sees`]: value, label, hint.
pub const SEES: [(&str, &str, &str); 3] = [
    (
        "auto",
        "Auto",
        "Reads the app's controls when it can, adds a screenshot when it must",
    ),
    (
        "pixels",
        "Screenshots",
        "Always looks at the screen, never at the app's controls",
    ),
    (
        "both",
        "Both",
        "Controls and a screenshot every step: steadiest, costs the most",
    ),
];

impl Default for Settings {
    fn default() -> Self {
        Self {
            provider: "claude".into(),
            model: MODELS[0].id.into(),
            custom_model: String::new(),
            custom_base_url: String::new(),
            effort: "low".into(),
            live: false,
            max_steps: 15,
            sees: "auto".into(),
            reflex: true,
            onboarded: false,
            voice_send: true,
        }
    }
}

fn path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("Wingmode").join("settings.json"))
}

impl Settings {
    pub fn load() -> Self {
        path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(p) = path() else { return };
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let tmp = p.with_extension("json.tmp");
            if let Err(e) = std::fs::write(&tmp, json).and_then(|()| std::fs::rename(&tmp, &p)) {
                let _ = std::fs::remove_file(&tmp);
                tracing::warn!("saving settings: {e}");
            }
        }
    }

    pub fn model_choice(&self) -> Option<&'static ModelChoice> {
        MODELS.iter().find(|m| m.id == self.model)
    }

    pub fn provider_choice(&self) -> &'static ProviderChoice {
        PROVIDERS
            .iter()
            .find(|p| p.id == self.provider)
            .unwrap_or(&PROVIDERS[0])
    }

    pub fn active_model(&self) -> &str {
        let p = self.provider_choice();
        if p.id == "claude" {
            &self.model
        } else if self.custom_model.trim().is_empty() {
            p.default_model
        } else {
            self.custom_model.trim()
        }
    }

    pub fn active_base_url(&self) -> &str {
        let p = self.provider_choice();
        if p.id == "local" && !self.custom_base_url.trim().is_empty() {
            self.custom_base_url.trim()
        } else {
            p.base_url
        }
    }
}

/// Estimated cost in US dollars. Cached input tokens are billed at a tenth of the input price.
pub fn cost(model: &str, input: u64, cached: u64, output: u64) -> Option<f64> {
    let m = MODELS.iter().find(|m| m.id == model)?;
    let fresh = input.saturating_sub(cached) as f64;
    Some((fresh * m.price.0 + cached as f64 * m.price.0 * 0.1 + output as f64 * m.price.1) / 1e6)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cost_counts_cache_at_a_tenth() {
        let c = cost("claude-haiku-5-5", 2000, 1000, 100).unwrap();
        assert!((c - (1000.0 * 0.1 + 1000.0 * 0.01 + 100.0 * 0.5) / 1e6).abs() < 1e-12);
        assert!(cost("unknown", 1, 0, 1).is_none());
    }

    #[test]
    fn unknown_fields_keep_defaults() {
        let s: Settings = serde_json::from_str(r#"{"live": true, "extra": 1}"#).unwrap();
        assert!(s.live);
        assert_eq!(s.model, "claude-haiku-5-5");
    }
}
