//! Picks the provider from the environment.
//!
//! `WINGMODE_PROVIDER=claude|openai` chooses explicitly. Without it, `WINGMODE_BASE_URL` means an
//! OpenAI-compatible endpoint; otherwise it is Claude, with credentials from
//! `ANTHROPIC_API_KEY`, `ANTHROPIC_AUTH_TOKEN` or an `ant auth login` profile.

use wingmode_core::{Error, PlanReply, PlanRequest, Provider, Result};

use crate::anthropic::{Claude, ClaudeConfig};
use crate::openai_compat::{OpenAiCompat, OpenAiCompatConfig};

/// Any configured provider. An enum rather than a trait object, because `Provider::plan`
/// returns `impl Future`.
pub enum AnyProvider {
    Claude(Claude),
    OpenAiCompat(OpenAiCompat),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderKind {
    Claude,
    OpenAiCompat,
}

impl ProviderKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::OpenAiCompat => "OpenAI-compatible",
        }
    }
}

/// Which provider the environment selects, or why none is.
pub fn kind_from_env() -> Result<ProviderKind> {
    let get = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
    if let Some(p) = get("WINGMODE_PROVIDER") {
        return match p.to_ascii_lowercase().as_str() {
            "claude" | "anthropic" => Ok(ProviderKind::Claude),
            "openai" | "openai-compat" | "openai_compat" => Ok(ProviderKind::OpenAiCompat),
            other => Err(Error::Other(format!(
                "WINGMODE_PROVIDER must be `claude` or `openai`, not `{other}`"
            ))),
        };
    }
    if get("WINGMODE_BASE_URL").is_some() {
        return Ok(ProviderKind::OpenAiCompat);
    }
    Ok(ProviderKind::Claude)
}

impl AnyProvider {
    pub fn from_env() -> Result<Self> {
        Self::from_env_with(|_| None)
    }

    /// As [`Self::from_env`], with `stored_key` giving the key kept in the credential store
    /// for a provider. Variables still win over a stored key.
    pub fn from_env_with(stored_key: impl Fn(ProviderKind) -> Option<String>) -> Result<Self> {
        Ok(match kind_from_env()? {
            ProviderKind::Claude => {
                let mut cfg = ClaudeConfig::from_env();
                cfg.api_key = stored_key(ProviderKind::Claude);
                Self::Claude(Claude::new(cfg)?)
            }
            ProviderKind::OpenAiCompat => Self::OpenAiCompat(OpenAiCompat::new(
                OpenAiCompatConfig::from_env_with_key(stored_key(ProviderKind::OpenAiCompat))?,
            )?),
        })
    }

    pub fn kind(&self) -> ProviderKind {
        match self {
            Self::Claude(_) => ProviderKind::Claude,
            Self::OpenAiCompat(_) => ProviderKind::OpenAiCompat,
        }
    }

    pub fn model(&self) -> &str {
        match self {
            Self::Claude(p) => p.model(),
            Self::OpenAiCompat(p) => p.model(),
        }
    }
}

impl Provider for AnyProvider {
    async fn plan(&self, req: &PlanRequest) -> Result<PlanReply> {
        match self {
            Self::Claude(p) => p.plan(req).await,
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
            Self::OpenAiCompat(p) => p.plan_streaming(req, on_line).await,
        }
    }
}
