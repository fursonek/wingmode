//! Which model plans the flight: the saved settings, with the environment's overrides.
//!
//! `WINGMODE_PROVIDER` picks a provider by id, `WINGMODE_BASE_URL` any OpenAI-compatible
//! address, `WINGMODE_MODEL` and `WINGMODE_EFFORT` the model and its effort,
//! `WINGMODE_TIMEOUT_SECS` how long to wait for an answer. Keys come from
//! `ANTHROPIC_API_KEY`, `ANTHROPIC_AUTH_TOKEN` or `ant auth login` for Claude, from
//! `WINGMODE_API_KEY` for the others, then from the credential store. A Claude subscription has
//! none: Claude Code is signed in to it.

use std::time::Duration;

use wingmode_config::{Secret, Settings};
use wingmode_core::{
    Error, PlanReply, PlanRequest, Price, Provider, Result, ServiceError, Trouble,
};

use crate::anthropic::{self, Claude, ClaudeConfig, env_credential};
use crate::catalog::{self, PROVIDERS, ProviderInfo};
use crate::claude_code::ClaudeCode;
use crate::openai_compat::{OpenAiCompat, OpenAiCompatConfig, host_name};

/// Where the key came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyFrom {
    Environment,
    Stored,
    /// No key found. Claude may still have an `ant auth login` profile; a local server needs
    /// none.
    Nowhere,
}

/// Everything needed to reach a model.
#[derive(Clone)]
pub struct Setup {
    /// The provider from the catalogue, or `None` for an address of the person's own.
    pub provider: Option<&'static ProviderInfo>,
    /// What to call it.
    pub name: String,
    /// Empty for Claude.
    pub base_url: String,
    pub model: String,
    pub effort: String,
    /// How long to wait for an answer, if the person or the environment says so.
    pub wait: Option<Duration>,
    pub key: Option<String>,
    pub key_from: KeyFrom,
    /// Refuse to leave this computer or the home network.
    pub local_only: bool,
}

/// A key must not end up in a log line.
impl std::fmt::Debug for Setup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Setup")
            .field("name", &self.name)
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field("effort", &self.effort)
            .field("wait", &self.wait)
            .field("key_from", &self.key_from)
            .field("local_only", &self.local_only)
            .finish_non_exhaustive()
    }
}

impl Setup {
    /// What `settings`, the environment and the credential store say.
    pub fn new(settings: &Settings) -> Result<Self> {
        let mut s = Self::resolve(
            settings,
            &|k| std::env::var(k).ok(),
            &|secret| match secret.get() {
                Ok(k) => k,
                Err(e) => {
                    tracing::warn!("reading a stored key: {e}");
                    None
                }
            },
        )?;
        if s.is_claude() && env_credential() {
            s.key_from = KeyFrom::Environment;
        }
        Ok(s)
    }

    fn resolve(
        settings: &Settings,
        env: &dyn Fn(&str) -> Option<String>,
        stored: &dyn Fn(Secret) -> Option<String>,
    ) -> Result<Self> {
        let get = |k: &str| env(k).filter(|v| !v.trim().is_empty());
        let mut settings = settings.clone();
        if let Some(p) = get("WINGMODE_PROVIDER") {
            let word = p.trim().to_ascii_lowercase();
            let id = match catalog::id_from_word(&word) {
                Some(id) => id,
                None => {
                    let ids: Vec<&str> = PROVIDERS.iter().map(|p| p.id).collect();
                    return Err(Error::Other(format!(
                        "WINGMODE_PROVIDER must be one of {}, not `{word}`",
                        ids.join(", ")
                    )));
                }
            };
            settings.provider = id.into();
        }
        let env_url = get("WINGMODE_BASE_URL").map(|u| u.trim().trim_end_matches('/').to_string());
        let info = match &env_url {
            // An address of the person's own; a known one keeps its name and its key.
            Some(u) => PROVIDERS.iter().find(|p| p.base_url == u),
            None => Some(catalog::provider(&settings.provider)),
        };
        let base_url = match (env_url, info) {
            (Some(u), _) => u,
            (None, Some(p)) if p.id == "local" && !settings.local_url.trim().is_empty() => {
                settings.local_url.trim().trim_end_matches('/').to_string()
            }
            (None, Some(p)) => p.base_url.to_string(),
            (None, None) => String::new(),
        };
        let saved = info
            .filter(|p| p.id == settings.provider)
            .and_then(|_| settings.model())
            .map(catalog::current);
        let model = get("WINGMODE_MODEL")
            .or_else(|| saved.map(Into::into))
            .or_else(|| info.map(|p| p.default_model().into()))
            .ok_or_else(|| {
                Error::Other(
                    "WINGMODE_MODEL is not set. Set it to a vision-capable model id.".into(),
                )
            })?;
        let is_claude = info.is_some_and(|p| p.id == "claude");
        // A key goes only to the service it was stored for, never to an address of one's own.
        let stored = || info.and_then(|p| Secret::from_word(p.id)).and_then(stored);
        let is_subscription = info.is_some_and(|p| p.id == "claude-code");
        let env_key = get("WINGMODE_API_KEY").filter(|_| !is_claude && !is_subscription);
        let (key, key_from) = match env_key {
            Some(k) => (Some(k.trim().to_string()), KeyFrom::Environment),
            None => match stored() {
                Some(k) => (Some(k), KeyFrom::Stored),
                None => (None, KeyFrom::Nowhere),
            },
        };
        let wait = get("WINGMODE_TIMEOUT_SECS")
            .and_then(|s| s.trim().parse().ok())
            .filter(|s| *s > 0)
            .map(Duration::from_secs)
            .or_else(|| settings.model_wait());
        Ok(Self {
            provider: info,
            name: info.map_or_else(|| host_name(&base_url), |p| p.name.into()),
            base_url,
            model,
            effort: get("WINGMODE_EFFORT").unwrap_or(settings.effort),
            wait,
            key,
            key_from,
            local_only: settings.local_only,
        })
    }

    pub fn is_claude(&self) -> bool {
        self.provider.is_some_and(|p| p.id == "claude")
    }

    /// Claude through the signed-in Claude Code, on the person's plan.
    pub fn is_subscription(&self) -> bool {
        self.provider.is_some_and(|p| p.id == "claude-code")
    }

    /// The model runs on this computer or the home network: nothing leaves for the internet.
    pub fn is_local(&self) -> bool {
        !self.is_claude() && catalog::is_local(&self.base_url)
    }

    /// The host that screenshots and text go to.
    pub fn host(&self) -> String {
        if self.is_claude() {
            // The SDK takes a proxy from this variable.
            std::env::var("ANTHROPIC_BASE_URL")
                .ok()
                .filter(|u| !u.trim().is_empty())
                .map_or_else(|| "api.anthropic.com".into(), |u| host_name(&u))
        } else if self.is_subscription() {
            "api.anthropic.com".into()
        } else {
            host_name(&self.base_url)
        }
    }

    /// How long to wait for an answer when nobody has set it.
    pub fn usual_wait(&self) -> Duration {
        if self.is_claude() || self.is_subscription() {
            anthropic::PATIENCE
        } else if self.is_local() {
            // The model may first have to be read from the disk.
            Duration::from_secs(180)
        } else {
            Duration::from_secs(45)
        }
    }

    /// What the model charges, if Wingmode knows.
    pub fn price(&self) -> Option<Price> {
        // A plan is not paid by the token.
        if self.is_subscription() {
            return None;
        }
        catalog::price_of(&self.model)
    }

    /// Everything is there to ask the model, as far as one can tell without asking.
    pub fn is_ready(&self) -> bool {
        self.key_from != KeyFrom::Nowhere || self.is_local() || self.is_subscription()
    }

    /// Sets up the client. Fails when the settings forbid the address or a key is missing.
    pub fn connect(&self) -> Result<AnyProvider> {
        if self.local_only && !self.is_local() {
            return Err(Error::Other(format!(
                "Local only is on, and {} is on the internet. Pick a local model, or turn Local only off in Settings.",
                self.name
            )));
        }
        let timeout = self.wait.unwrap_or_else(|| self.usual_wait());
        if self.is_claude() {
            let mut cfg = ClaudeConfig::new(self.model.clone(), self.effort.clone());
            cfg.api_key = self.key.clone();
            cfg.timeout = timeout;
            return Ok(AnyProvider::Claude(Claude::new(cfg)?));
        }
        if self.is_subscription() {
            return Ok(AnyProvider::ClaudeCode(ClaudeCode::new(
                self.model.clone(),
                self.effort.clone(),
                timeout,
            )));
        }
        if !self.is_ready() {
            let page = self.provider.map_or("", |p| p.key_page);
            return Err(ServiceError::new(&self.name, Trouble::Key, "no key")
                .say(if page.is_empty() {
                    format!("{} needs an API key: set WINGMODE_API_KEY.", self.name)
                } else {
                    format!(
                        "{} needs an API key. Get one at {page} and add it in Settings.",
                        self.name
                    )
                })
                .into());
        }
        Ok(AnyProvider::OpenAiCompat(OpenAiCompat::new(
            OpenAiCompatConfig {
                name: self.name.clone(),
                base_url: self.base_url.clone(),
                api_key: self.key.clone(),
                model: self.model.clone(),
                effort: self.effort.clone(),
                timeout,
            },
        )?))
    }
}

/// Any configured provider. An enum rather than a trait object, because `Provider::plan`
/// returns `impl Future`.
pub enum AnyProvider {
    Claude(Claude),
    ClaudeCode(ClaudeCode),
    OpenAiCompat(OpenAiCompat),
}

impl AnyProvider {
    pub fn model(&self) -> &str {
        match self {
            Self::Claude(p) => p.model(),
            Self::ClaudeCode(p) => p.model(),
            Self::OpenAiCompat(p) => p.model(),
        }
    }

    /// Before a flight: fails early when Claude has no credential at all (the others say so
    /// when asked), and finds out which model a local server runs.
    pub async fn check_credentials(&self) -> Result<()> {
        match self {
            Self::Claude(p) => p.check_credentials().await,
            Self::ClaudeCode(p) => p.check_credentials().await,
            Self::OpenAiCompat(p) => {
                p.settle().await;
                Ok(())
            }
        }
    }

    /// Asks the service whether the key and the model work.
    pub async fn test_key(&self) -> Result<()> {
        match self {
            Self::Claude(p) => p.test_key().await,
            Self::ClaudeCode(p) => p.test_key().await,
            Self::OpenAiCompat(p) => {
                p.settle().await;
                p.test_key().await
            }
        }
    }
}

impl Provider for AnyProvider {
    fn points_in_thousandths(&self) -> bool {
        match self {
            Self::Claude(p) => p.points_in_thousandths(),
            Self::ClaudeCode(p) => p.points_in_thousandths(),
            Self::OpenAiCompat(p) => p.points_in_thousandths(),
        }
    }

    fn warm(&self) -> impl Future<Output = ()> + Send + 'static {
        let (claude, code, other) = match self {
            Self::Claude(p) => (Some(p.warm()), None, None),
            Self::ClaudeCode(p) => (None, Some(p.warm()), None),
            Self::OpenAiCompat(p) => (None, None, Some(p.warm())),
        };
        async move {
            if let Some(w) = claude {
                w.await;
            }
            if let Some(w) = code {
                w.await;
            }
            if let Some(w) = other {
                w.await;
            }
        }
    }

    async fn plan(&self, req: &PlanRequest) -> Result<PlanReply> {
        match self {
            Self::Claude(p) => p.plan(req).await,
            Self::ClaudeCode(p) => p.plan(req).await,
            Self::OpenAiCompat(p) => p.plan(req).await,
        }
    }

    async fn plan_streaming(
        &self,
        req: &PlanRequest,
        on_line: &(dyn Fn(&str) + Sync),
    ) -> Result<PlanReply> {
        match self {
            Self::Claude(p) => p.plan_streaming(req, on_line).await,
            Self::ClaudeCode(p) => p.plan_streaming(req, on_line).await,
            Self::OpenAiCompat(p) => p.plan_streaming(req, on_line).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every provider that takes a key has a stored one called `<provider>-key`.
    fn setup(settings: &Settings, env: &[(&str, &str)]) -> Result<Setup> {
        Setup::resolve(
            settings,
            &|k| {
                env.iter()
                    .find(|(n, _)| *n == k)
                    .map(|(_, v)| v.to_string())
            },
            &|s| Some(format!("{}-key", s.name())),
        )
    }

    fn on(provider: &str) -> Settings {
        Settings {
            provider: provider.into(),
            ..Settings::default()
        }
    }

    #[test]
    fn each_provider_gets_its_own_key_and_address() {
        for p in &PROVIDERS {
            let s = setup(&on(p.id), &[]).unwrap();
            let key = (p.id != "claude-code").then(|| format!("{}-key", p.id));
            assert_eq!(s.key, key);
            assert_eq!(s.base_url, p.base_url);
            assert_eq!(s.model, p.default_model());
            assert_eq!(s.is_local(), p.id == "local");
        }
    }

    #[test]
    fn a_subscription_needs_no_key_and_has_no_price() {
        let env = [
            ("WINGMODE_PROVIDER", "Claude-Code"),
            ("WINGMODE_API_KEY", "k"),
            ("WINGMODE_MODEL", "claude-haiku-5-5"),
        ];
        let mut s = setup(&on("openai"), &env).unwrap();
        assert!(s.is_subscription() && !s.is_claude() && !s.is_local());
        assert!(s.is_ready());
        assert_eq!((&s.key, s.price()), (&None, None));
        assert!(matches!(s.connect(), Ok(AnyProvider::ClaudeCode(_))));
        s.local_only = true;
        assert!(s.connect().is_err());
    }

    #[test]
    fn a_stored_key_never_goes_to_an_unknown_address() {
        let env = [
            ("WINGMODE_BASE_URL", "https://proxy.example.com/v1/"),
            ("WINGMODE_MODEL", "m"),
        ];
        let s = setup(&on("openai"), &env).unwrap();
        assert_eq!(s.key, None);
        assert_eq!(s.name, "proxy.example.com");
        assert_eq!(s.base_url, "https://proxy.example.com/v1");
        let e = s.connect().err().unwrap();
        assert_eq!(e.trouble(), Some(Trouble::Key));
        // A known address keeps its own key.
        let env = [("WINGMODE_BASE_URL", "https://api.openai.com/v1")];
        let s = setup(&on("claude"), &env).unwrap();
        assert_eq!(s.key.as_deref(), Some("openai-key"));
        assert_eq!(s.model, "gpt-6-luna");
    }

    #[test]
    fn the_environment_overrides_the_settings() {
        let env = [
            ("WINGMODE_PROVIDER", "Google"),
            ("WINGMODE_MODEL", "gemini-4-carbon"),
            ("WINGMODE_API_KEY", " k "),
            ("WINGMODE_EFFORT", "high"),
        ];
        let s = setup(&on("claude"), &env).unwrap();
        assert_eq!(
            (s.name.as_str(), s.model.as_str()),
            ("Gemini", "gemini-4-carbon")
        );
        assert_eq!(s.key.as_deref(), Some("k"));
        assert_eq!(
            (s.key_from, s.effort.as_str()),
            (KeyFrom::Environment, "high")
        );
        assert!(setup(&on("claude"), &[("WINGMODE_PROVIDER", "nobody")]).is_err());
        // Claude's SDK reads its own variables; this one is for the others.
        let s = setup(&on("claude"), &[("WINGMODE_API_KEY", "k")]).unwrap();
        assert_eq!(s.key.as_deref(), Some("claude-key"));
    }

    #[test]
    fn the_wait_is_set_or_goes_by_the_service() {
        let secs = |s: &Setup| s.wait.unwrap_or_else(|| s.usual_wait()).as_secs();
        for (provider, usual) in [
            ("claude", 90),
            ("claude-code", 90),
            ("openai", 45),
            ("local", 180),
        ] {
            let mut settings = on(provider);
            assert_eq!(secs(&setup(&settings, &[]).unwrap()), usual);
            settings.model_wait_secs = 400;
            assert_eq!(secs(&setup(&settings, &[]).unwrap()), 400);
            for (env, waits) in [(" 7 ", 7), ("0", 400), ("soon", 400)] {
                let s = setup(&settings, &[("WINGMODE_TIMEOUT_SECS", env)]).unwrap();
                assert_eq!(secs(&s), waits);
            }
        }
    }

    #[test]
    fn local_only_refuses_the_internet() {
        let mut settings = on("gemini");
        settings.local_only = true;
        let e = setup(&settings, &[]).unwrap().connect().err().unwrap();
        assert!(e.to_string().contains("Local only is on"), "{e}");
        settings.provider = "local".into();
        assert!(setup(&settings, &[]).unwrap().connect().is_ok());
        settings.local_url = "https://api.example.com/v1".into();
        assert!(setup(&settings, &[]).unwrap().connect().is_err());
    }

    #[test]
    fn a_retired_model_moves_on() {
        let mut settings = on("claude");
        settings.set_model("claude-opus-5-5");
        assert_eq!(setup(&settings, &[]).unwrap().model, "claude-opus-5-6");
        settings.set_model("claude-fable-5-2");
        assert_eq!(setup(&settings, &[]).unwrap().model, "claude-fable-5-2");
    }

    #[test]
    fn debug_hides_the_key() {
        let s = setup(&on("openai"), &[]).unwrap();
        assert!(!format!("{s:?}").contains("openai-key"));
    }
}
