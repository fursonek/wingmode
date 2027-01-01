//! Claude through the official Anthropic SDK.
//!
//! One request per step: the system prompt (cached), then one user turn with the screenshot
//! first and the task text after it. The image is sent at the size Wingmode encoded it, and the
//! server is told to fail rather than resize it, so the model's pixel coordinates always match
//! the image the loop maps back to the screen.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anthropic::error::{ApiErrorKind, ErrorCode};
use anthropic::types::messages::{
    Base64ImageSourceMediaType, CacheControl, ContentBlockParam, EffortLevel, ImageBlockParam,
    ImageBlockParamSource, ImageTransformationsParam, ImageTransformationsParamOversizedImage,
    Message, MessageCreateParams, MessageParam, OutputConfig, StopReason, TextBlockParam,
    ThinkingConfigAdaptive,
};
use anthropic::{CallError, StreamError};
use base64::Engine as _;
use wingmode_core::{
    Error, PlanReply, PlanRequest, Provider, Result, ServiceError, Trouble, Usage,
};

use crate::lines::{Lines, answer};

/// The service's name in messages to the person.
const NAME: &str = "Claude";

/// How long a reply may take when nobody set it.
pub const PATIENCE: Duration = Duration::from_secs(90);

/// Thinking and its depth count against `max_tokens`, so never ask for less than this.
const MIN_MAX_TOKENS: u32 = 4096;

#[derive(Debug, Clone)]
pub struct ClaudeConfig {
    pub model: String,
    /// `low`, `medium`, `high`, `xhigh` or `max`. `low` keeps each step quick.
    pub effort: String,
    pub timeout: Duration,
    /// For tests and proxies; normally `None` (the SDK reads `ANTHROPIC_BASE_URL`).
    pub base_url: Option<String>,
    /// A key from the credential store. Used only when neither `ANTHROPIC_API_KEY` nor
    /// `ANTHROPIC_AUTH_TOKEN` is set; with no key at all the SDK falls back to an
    /// `ant auth login` profile.
    pub api_key: Option<String>,
}

impl ClaudeConfig {
    /// Credentials come from the SDK's own variables unless `api_key` is set.
    pub fn new(model: impl Into<String>, effort: impl Into<String>) -> Self {
        Self {
            model: model.into(),
            effort: effort.into(),
            // Covers the whole streamed reply, not just the wait for its first byte.
            timeout: PATIENCE,
            base_url: None,
            api_key: None,
        }
    }
}

pub struct Claude {
    cfg: ClaudeConfig,
    effort: EffortLevel,
    client: anthropic::Client,
    /// Let another Claude model answer a step this one's safety check declines by mistake.
    fallbacks: AtomicBool,
}

/// The models whose requests may name a fallback. Haiku has none.
fn has_fallback(model: &str) -> bool {
    ["claude-opus-5", "claude-sonnet-5-", "claude-fable-5"]
        .iter()
        .any(|m| model.starts_with(m))
}

const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";

/// What a failed call means for the person.
fn call_error(model: &str, e: &CallError) -> Error {
    if matches!(e, CallError::Timeout(_)) {
        return ServiceError::slow(NAME, e.to_string()).into();
    }
    let trouble = match e {
        CallError::Api(a) if a.error_code() == Some(&ErrorCode::EnforcedSpendLimitReached) => {
            Trouble::Credit
        }
        CallError::Api(a) => kind_of_trouble(a.kind()),
        CallError::Connection(_) => Trouble::Unreachable,
        // The credential could not be read or refreshed.
        CallError::Request(_) => Trouble::Key,
        _ => Trouble::Rejected,
    };
    trouble_with(model, trouble, e.to_string())
}

/// What a broken stream means.
fn stream_error(model: &str, e: &StreamError) -> Error {
    if matches!(e, StreamError::Timeout(_)) {
        return ServiceError::slow(NAME, e.to_string()).into();
    }
    let trouble = match e {
        StreamError::Event(e) => kind_of_trouble(e.kind()),
        StreamError::Connection(_) => Trouble::Unreachable,
        _ => Trouble::Rejected,
    };
    trouble_with(model, trouble, e.to_string())
}

fn kind_of_trouble(kind: ApiErrorKind) -> Trouble {
    use ApiErrorKind as K;
    match kind {
        K::Authentication | K::PermissionDenied => Trouble::Key,
        K::PaymentRequired => Trouble::Credit,
        K::NotFound => Trouble::Model,
        K::RateLimit => Trouble::RateLimit,
        K::RequestTimeout
        | K::Conflict
        | K::InternalServerError
        | K::ServiceUnavailable
        | K::GatewayTimeout
        | K::Overloaded => Trouble::Busy,
        _ => Trouble::Rejected,
    }
}

fn trouble_with(model: &str, trouble: Trouble, detail: String) -> Error {
    tracing::debug!(?trouble, %detail, "Claude did not answer");
    // An account without credit is told so in a 400.
    let trouble = if trouble == Trouble::Rejected && detail.contains("credit balance") {
        Trouble::Credit
    } else {
        trouble
    };
    let e = ServiceError::new(NAME, trouble, detail);
    match trouble {
        Trouble::Key => e.say(
            "Claude did not accept the API key. Copy it again from platform.claude.com, or run `ant auth login`.",
        ),
        Trouble::Credit => e.say(
            "The Claude account is out of credit. Top it up at platform.claude.com, then try again.",
        ),
        Trouble::Model => e.say(format!(
            "{model} is not available to this key. Pick another model in Settings."
        )),
        _ => e,
    }
    .into()
}

/// Whether a Claude credential variable is set; it outranks a stored key.
pub fn env_credential() -> bool {
    ["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"]
        .iter()
        .any(|k| std::env::var(k).is_ok_and(|v| !v.trim().is_empty()))
}

fn effort_level(word: &str) -> Result<EffortLevel> {
    Ok(match word.to_ascii_lowercase().as_str() {
        "low" => EffortLevel::Low,
        "medium" => EffortLevel::Medium,
        "high" => EffortLevel::High,
        "xhigh" => EffortLevel::XHigh,
        "max" => EffortLevel::Max,
        other => {
            return Err(Error::Other(format!(
                "the effort must be low, medium, high, xhigh or max, not `{other}`"
            )));
        }
    })
}

impl Claude {
    pub fn new(cfg: ClaudeConfig) -> Result<Self> {
        let effort = effort_level(&cfg.effort)?;
        let mut builder = anthropic::ClientBuilder::from_env()
            .timeout(cfg.timeout)
            .max_retries(1);
        if let Some(url) = &cfg.base_url {
            builder = builder.base_url(url.clone());
        }
        if let Some(key) = &cfg.api_key
            && !env_credential()
        {
            let key = wingmode_config::clean_key(key);
            if !key.is_empty() {
                builder = builder.api_key(key.to_string());
            }
        }
        let client = builder
            .build()
            .map_err(|e| Error::Model(format!("Claude client: {e}")))?;
        Ok(Self {
            fallbacks: AtomicBool::new(has_fallback(&cfg.model)),
            cfg,
            effort,
            client,
        })
    }

    pub fn model(&self) -> &str {
        &self.cfg.model
    }

    /// Checks that a credential is available (a variable or an `ant auth login` profile)
    /// without sending a request to the model.
    pub async fn check_credentials(&self) -> Result<()> {
        self.client.authorization().await.map(|_| ()).map_err(|e| {
            ServiceError::new(NAME, Trouble::Key, e.to_string())
                .say(
                    "Claude needs an API key. Add one from platform.claude.com in Settings, or run `ant auth login`.",
                )
                .into()
        })
    }

    /// Checks the key and the model with a free request (`GET /v1/models/{id}`), and says what is
    /// wrong in words a person can act on.
    pub async fn test_key(&self) -> Result<()> {
        self.client
            .models()
            .retrieve(self.cfg.model.as_str())
            .await
            .map(|_| ())
            .map_err(|e| call_error(&self.cfg.model, &e))
    }

    fn params(&self, req: &PlanRequest) -> MessageCreateParams {
        let mut content: Vec<ContentBlockParam> = Vec::with_capacity(2);
        if let Some(jpeg) = &req.image_jpeg {
            let b64 = base64::engine::general_purpose::STANDARD.encode(jpeg);
            let image = ImageBlockParam::new(ImageBlockParamSource::base64(
                b64,
                Base64ImageSourceMediaType::Jpeg,
            ))
            .transformations(
                ImageTransformationsParam::new()
                    .oversized_image(ImageTransformationsParamOversizedImage::Error),
            );
            content.push(image.into());
        }
        content.push(TextBlockParam::new(req.user.clone()).into());

        // The system prompt is byte-stable across steps and flights, so it is cached.
        let system =
            TextBlockParam::new(req.system.clone()).cache_control(CacheControl::ephemeral());
        MessageCreateParams::new(
            self.cfg.model.clone(),
            [MessageParam::user(content)],
            i64::from(req.max_tokens.max(MIN_MAX_TOKENS)),
        )
        .system([system])
        .thinking(ThinkingConfigAdaptive::new())
        .output_config(OutputConfig::new().effort(self.effort.clone()))
    }

    /// A request that did not get through. `None` when it is worth sending again, now without
    /// the fallback model: an account or a proxy may not know that beta.
    fn failed(&self, e: &CallError, had_fallback: bool) -> Option<Error> {
        if had_fallback
            && matches!(e, CallError::Api(a) if a.kind() == ApiErrorKind::BadRequest)
            && !e.to_string().contains("credit balance")
        {
            tracing::debug!("asking again without a fallback model: {e}");
            self.fallbacks.store(false, Ordering::Relaxed);
            return None;
        }
        Some(call_error(&self.cfg.model, e))
    }
}

/// `params` with the service's own choice of fallback model.
fn with_fallback(params: MessageCreateParams) -> MessageCreateParams {
    params.extra_field("fallbacks", "default")
}

impl Claude {
    fn reply(&self, message: &Message) -> Result<PlanReply> {
        let text = message.text();
        match &message.stop_reason {
            Some(StopReason::Refusal) => {
                return Err(ServiceError::new(
                    NAME,
                    Trouble::Refused,
                    format!("{:?}", message.stop_details),
                )
                .into());
            }
            Some(StopReason::MaxTokens) if text.trim().is_empty() => {
                return Err(Error::Model(
                    "Claude thought for too long to write a plan. Lower the thinking effort in Settings."
                        .into(),
                ));
            }
            _ => {}
        }

        let u = &message.usage;
        let cached = u.cache_read_input_tokens.unwrap_or(0).max(0) as u64;
        let written = u.cache_creation_input_tokens.unwrap_or(0).max(0) as u64;
        let usage = Usage {
            input_tokens: u.input_tokens.max(0) as u64 + cached + written,
            output_tokens: u.output_tokens.max(0) as u64,
            cached_input_tokens: cached,
        };
        tracing::debug!(
            model = %self.cfg.model,
            input = usage.input_tokens,
            cached,
            output = usage.output_tokens,
            "Claude replied"
        );
        Ok(PlanReply {
            text: answer(&text),
            usage,
        })
    }
}

impl Provider for Claude {
    /// Reads the model's description, a free request.
    fn warm(&self) -> impl Future<Output = ()> + Send + 'static {
        let client = self.client.clone();
        let model = self.cfg.model.clone();
        async move {
            let t = std::time::Instant::now();
            let ok = client.models().retrieve(model.as_str()).await.is_ok();
            tracing::debug!(ms = t.elapsed().as_millis() as u64, ok, "connection warmed");
        }
    }

    async fn plan(&self, req: &PlanRequest) -> Result<PlanReply> {
        loop {
            let fallback = self.fallbacks.load(Ordering::Relaxed);
            let mut params = self.params(req);
            if fallback {
                params = with_fallback(params);
            }
            let mut call = self.client.messages().create(params);
            if fallback {
                call = call.header("anthropic-beta", FALLBACK_BETA);
            }
            match call.await {
                Ok(message) => return self.reply(&message),
                Err(e) => {
                    if let Some(e) = self.failed(&e, fallback) {
                        return Err(e);
                    }
                }
            }
        }
    }

    async fn plan_streaming(
        &self,
        req: &PlanRequest,
        on_line: &(dyn Fn(&str) + Sync),
    ) -> Result<PlanReply> {
        let broken = |e: StreamError| stream_error(&self.cfg.model, &e);
        let mut stream = loop {
            let fallback = self.fallbacks.load(Ordering::Relaxed);
            let mut params = self.params(req);
            if fallback {
                params = with_fallback(params);
            }
            let mut call = self.client.messages().create_stream(params);
            if fallback {
                call = call.header("anthropic-beta", FALLBACK_BETA);
            }
            match call.accumulate().await {
                Ok(s) => break s,
                Err(e) => {
                    if let Some(e) = self.failed(&e, fallback) {
                        return Err(e);
                    }
                }
            }
        };
        let mut lines = Lines::default();
        while let Some(event) = stream.try_next().await.map_err(broken)? {
            if let Some(delta) = event.text_delta() {
                lines.push(delta, on_line);
            }
        }
        lines.finish(on_line);
        let message = stream.final_message().await.map_err(broken)?;
        self.reply(&message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const DEFAULT_MODEL: &str = "claude-haiku-5-5";

    fn config(url: String) -> ClaudeConfig {
        ClaudeConfig {
            timeout: Duration::from_secs(5),
            base_url: Some(url),
            api_key: Some("test-key".into()),
            ..ClaudeConfig::new(DEFAULT_MODEL, "low")
        }
    }

    fn reply(stop: &str, text: &str) -> serde_json::Value {
        json!({
            "id": "msg_test",
            "type": "message",
            "role": "assistant",
            "model": DEFAULT_MODEL,
            "content": [{"type": "text", "text": text}],
            "stop_reason": stop,
            "stop_sequence": null,
            "usage": {
                "input_tokens": 100,
                "output_tokens": 30,
                "cache_read_input_tokens": 900,
                "cache_creation_input_tokens": 0
            }
        })
    }

    fn request() -> PlanRequest {
        PlanRequest {
            system: "system".into(),
            user: "Task: open Notepad".into(),
            image_jpeg: Some(vec![0xff, 0xd8, 0xff]),
            max_tokens: 400,
        }
    }

    #[tokio::test]
    async fn sends_image_first_and_caches_the_system_prompt() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/messages"))
            .respond_with(ResponseTemplate::new(200).set_body_json(reply("end_turn", "key win+r")))
            .expect(1)
            .mount(&server)
            .await;

        let claude = Claude::new(config(server.uri())).unwrap();
        let out = claude.plan(&request()).await.unwrap();
        assert_eq!(out.text, "key win+r");
        assert_eq!(out.usage.input_tokens, 1000);
        assert_eq!(out.usage.cached_input_tokens, 900);

        let received = &server.received_requests().await.unwrap()[0];
        let auth = ["x-api-key", "authorization"];
        assert!(
            auth.iter().any(|h| received.headers.contains_key(*h)),
            "no credential sent"
        );
        let sent: serde_json::Value = serde_json::from_slice(&received.body).unwrap();
        assert_eq!(sent["model"], DEFAULT_MODEL);
        assert_eq!(sent["max_tokens"], MIN_MAX_TOKENS);
        assert_eq!(sent["thinking"]["type"], "adaptive");
        assert_eq!(sent["output_config"]["effort"], "low");
        assert_eq!(sent["system"][0]["cache_control"]["type"], "ephemeral");
        let content = &sent["messages"][0]["content"];
        assert_eq!(content[0]["type"], "image");
        assert_eq!(content[0]["source"]["media_type"], "image/jpeg");
        assert_eq!(content[0]["transformations"]["oversized_image"], "error");
        assert_eq!(content[1]["text"], "Task: open Notepad");
        assert!(sent.get("temperature").is_none());
        // Haiku has no fallback and rejects a request that names one.
        assert!(sent.get("fallbacks").is_none());
    }

    #[tokio::test]
    async fn refusal_is_an_error() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(reply("refusal", "")))
            .mount(&server)
            .await;
        let claude = Claude::new(config(server.uri())).unwrap();
        let err = claude.plan(&request()).await.unwrap_err();
        assert_eq!(err.trouble(), Some(Trouble::Refused));
        assert!(err.to_string().contains("declined"), "{err}");
    }

    /// Opus and Sonnet may hand a step to another model. A server that does not know the field
    /// is asked again without it, once.
    #[tokio::test]
    async fn a_fallback_is_asked_for_and_can_be_refused() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(wiremock::matchers::header("anthropic-beta", FALLBACK_BETA))
            .and(wiremock::matchers::body_partial_json(
                json!({"fallbacks": "default"}),
            ))
            .respond_with(ResponseTemplate::new(400).set_body_json(json!({
                "type": "error",
                "error": {"type": "invalid_request_error", "message": "fallbacks: Extra inputs"}
            })))
            .with_priority(1)
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(reply("end_turn", "done")))
            .with_priority(2)
            .expect(2)
            .mount(&server)
            .await;
        let claude = Claude::new(ClaudeConfig {
            model: "claude-sonnet-5-6".into(),
            ..config(server.uri())
        })
        .unwrap();
        assert_eq!(claude.plan(&request()).await.unwrap().text, "done");
        assert_eq!(claude.plan(&request()).await.unwrap().text, "done");
    }

    #[tokio::test]
    async fn errors_say_what_to_do() {
        for (status, kind, said, trouble, words) in [
            (
                401,
                "authentication_error",
                "invalid x-api-key",
                Trouble::Key,
                "platform.claude.com",
            ),
            (
                404,
                "not_found_error",
                "model: x",
                Trouble::Model,
                "Pick another model",
            ),
            (529, "overloaded_error", "Overloaded", Trouble::Busy, "busy"),
            (
                429,
                "rate_limit_error",
                "slow",
                Trouble::RateLimit,
                "slow down",
            ),
            (
                400,
                "invalid_request_error",
                "Your credit balance is too low",
                Trouble::Credit,
                "out of credit",
            ),
        ] {
            let server = MockServer::start().await;
            Mock::given(method("POST"))
                .respond_with(ResponseTemplate::new(status).set_body_json(json!({
                    "type": "error", "error": {"type": kind, "message": said}
                })))
                .mount(&server)
                .await;
            let claude = Claude::new(config(server.uri())).unwrap();
            let e = claude.plan(&request()).await.unwrap_err();
            assert_eq!(e.trouble(), Some(trouble), "{status}");
            assert!(e.to_string().contains(words), "{e}");
        }
        let e = Claude::new(config("http://127.0.0.1:9".into()))
            .unwrap()
            .plan(&request())
            .await
            .unwrap_err();
        assert!(e.is_transient(), "{e}");
    }

    #[tokio::test]
    async fn streams_lines_from_sse() {
        let events = [
            json!({"type": "message_start", "message": {
                "id": "msg_s", "type": "message", "role": "assistant", "model": DEFAULT_MODEL,
                "content": [], "stop_reason": null, "stop_sequence": null,
                "usage": {"input_tokens": 100, "output_tokens": 1,
                          "cache_read_input_tokens": 900, "cache_creation_input_tokens": 0}}}),
            json!({"type": "content_block_start", "index": 0,
                   "content_block": {"type": "text", "text": ""}}),
            json!({"type": "content_block_delta", "index": 0,
                   "delta": {"type": "text_delta", "text": "key win\ntype \"note"}}),
            json!({"type": "content_block_delta", "index": 0,
                   "delta": {"type": "text_delta", "text": "pad\"\ndone"}}),
            json!({"type": "content_block_stop", "index": 0}),
            json!({"type": "message_delta", "delta": {"stop_reason": "end_turn", "stop_sequence": null},
                   "usage": {"output_tokens": 12}}),
            json!({"type": "message_stop"}),
        ];
        let body: String = events
            .iter()
            .map(|e| format!("event: {}\ndata: {e}\n\n", e["type"].as_str().unwrap()))
            .collect();
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/messages"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("content-type", "text/event-stream")
                    .set_body_string(body),
            )
            .mount(&server)
            .await;
        let claude = Claude::new(config(server.uri())).unwrap();
        let got = std::sync::Mutex::new(Vec::new());
        let out = claude
            .plan_streaming(&request(), &|l: &str| {
                got.lock().unwrap().push(l.to_string())
            })
            .await
            .unwrap();
        assert_eq!(
            *got.lock().unwrap(),
            ["key win", "type \"notepad\"", "done"]
        );
        assert_eq!(out.text, "key win\ntype \"notepad\"\ndone");
        assert_eq!(out.usage.output_tokens, 12);
        assert_eq!(out.usage.cached_input_tokens, 900);
    }

    #[test]
    fn effort_words() {
        assert!(effort_level("LOW").is_ok());
        assert!(effort_level("turbo").is_err());
    }
}
