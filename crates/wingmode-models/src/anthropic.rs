//! Claude through the official Anthropic SDK.
//!
//! One request per step: the system prompt (cached), then one user turn with the screenshot
//! first and the task text after it. The image is sent at the size Wingmode encoded it, and the
//! server is told to fail rather than resize it, so the model's pixel coordinates always match
//! the image the loop maps back to the screen.

use std::time::Duration;

use anthropic::types::messages::{
    Base64ImageSourceMediaType, CacheControl, ContentBlockParam, EffortLevel, ImageBlockParam,
    ImageBlockParamSource, ImageTransformationsParam, ImageTransformationsParamOversizedImage,
    MessageCreateParams, MessageParam, OutputConfig, StopReason, TextBlockParam,
    ThinkingConfigAdaptive,
};
use base64::Engine as _;
use wingmode_core::{Error, PlanReply, PlanRequest, Provider, Result, Usage};

/// The default model: fast and cheap enough to look at the screen on every step.
pub const DEFAULT_MODEL: &str = "claude-haiku-5-5";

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
    /// Reads `WINGMODE_MODEL` (default `claude-haiku-5-5`), `WINGMODE_EFFORT` (default `low`)
    /// and `WINGMODE_TIMEOUT_SECS`. Credentials come from the SDK's own variables.
    pub fn from_env() -> Self {
        let get = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
        Self {
            model: get("WINGMODE_MODEL").unwrap_or_else(|| DEFAULT_MODEL.into()),
            effort: get("WINGMODE_EFFORT").unwrap_or_else(|| "low".into()),
            timeout: get("WINGMODE_TIMEOUT_SECS")
                .and_then(|s| s.parse::<u64>().ok())
                .map(Duration::from_secs)
                .unwrap_or(Duration::from_secs(45)),
            base_url: None,
            api_key: None,
        }
    }
}

pub struct Claude {
    cfg: ClaudeConfig,
    effort: EffortLevel,
    client: anthropic::Client,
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
                "WINGMODE_EFFORT must be low, medium, high, xhigh or max, not `{other}`"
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
            builder = builder.api_key(key.clone());
        }
        let client = builder
            .build()
            .map_err(|e| Error::Model(format!("Claude client: {e}")))?;
        Ok(Self {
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
            Error::Model(format!(
                "no Claude credential: run `ant auth login`, or set ANTHROPIC_API_KEY ({e})"
            ))
        })
    }

    /// Opens the connection to the API ahead of the first plan with a free request, so the TLS
    /// handshake overlaps with capturing and encoding the screen. Spawn it on a runtime with a
    /// worker thread.
    pub fn warm(&self) -> impl Future<Output = ()> + Send + 'static {
        let client = self.client.clone();
        let model = self.cfg.model.clone();
        async move {
            let t = std::time::Instant::now();
            let ok = client.models().retrieve(model.as_str()).await.is_ok();
            tracing::debug!(ms = t.elapsed().as_millis() as u64, ok, "connection warmed");
        }
    }

    /// Checks the key and the model with a free request (`GET /v1/models/{id}`), and says what is
    /// wrong in words a person can act on.
    pub async fn test_key(&self) -> Result<()> {
        use anthropic::error::CallError as E;
        match self.client.models().retrieve(self.cfg.model.as_str()).await {
            Ok(_) => Ok(()),
            Err(E::Api(e)) => Err(Error::Model(match e.status().as_u16() {
                401 => {
                    "Claude did not accept this key. Copy it again from platform.claude.com.".into()
                }
                403 => format!("This key may not use {}.", self.cfg.model),
                404 => format!("{} is not available to this key.", self.cfg.model),
                429 => "Claude asked to slow down. Try again in a minute.".into(),
                s => format!("Claude answered {s}: {e}"),
            })),
            Err(E::Connection(_) | E::Timeout(_)) => Err(Error::Model(
                "Could not reach Claude. Check the internet connection.".into(),
            )),
            Err(e) => Err(Error::Model(format!("Claude: {e}"))),
        }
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
}

/// Splits streamed text into finished lines.
#[derive(Default)]
struct Lines(String);

impl Lines {
    fn push(&mut self, delta: &str, on_line: &(dyn Fn(&str) + Sync)) {
        self.0.push_str(delta);
        while let Some(i) = self.0.find('\n') {
            on_line(self.0[..i].trim_end_matches('\r'));
            self.0.drain(..=i);
        }
    }

    fn finish(self, on_line: &(dyn Fn(&str) + Sync)) {
        if !self.0.trim().is_empty() {
            on_line(self.0.trim_end_matches('\r'));
        }
    }
}

impl Claude {
    fn reply(&self, message: &anthropic::types::messages::Message) -> Result<PlanReply> {
        let text = message.text();
        match &message.stop_reason {
            Some(StopReason::Refusal) => {
                return Err(Error::Model(format!(
                    "Claude declined this step: {:?}",
                    message.stop_details
                )));
            }
            Some(StopReason::MaxTokens) if text.trim().is_empty() => {
                return Err(Error::Model(
                    "Claude ran out of tokens before writing a plan; lower WINGMODE_EFFORT".into(),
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
        Ok(PlanReply { text, usage })
    }
}

impl Provider for Claude {
    async fn plan(&self, req: &PlanRequest) -> Result<PlanReply> {
        let message = self
            .client
            .messages()
            .create(self.params(req))
            .await
            .map_err(|e| Error::Model(format!("Claude: {e}")))?;
        self.reply(&message)
    }

    async fn plan_streaming(
        &self,
        req: &PlanRequest,
        on_line: &(dyn Fn(&str) + Sync),
    ) -> Result<PlanReply> {
        fn err(e: impl std::fmt::Display) -> Error {
            Error::Model(format!("Claude: {e}"))
        }
        let mut stream = self
            .client
            .messages()
            .create_stream(self.params(req))
            .accumulate()
            .await
            .map_err(err)?;
        let mut lines = Lines::default();
        while let Some(event) = stream.try_next().await.map_err(err)? {
            if let Some(delta) = event.text_delta() {
                lines.push(delta, on_line);
            }
        }
        lines.finish(on_line);
        let message = stream.final_message().await.map_err(err)?;
        self.reply(&message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn config(url: String) -> ClaudeConfig {
        ClaudeConfig {
            model: DEFAULT_MODEL.into(),
            effort: "low".into(),
            timeout: Duration::from_secs(5),
            base_url: Some(url),
            api_key: Some("test-key".into()),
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
    }

    #[tokio::test]
    async fn refusal_is_an_error() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(reply("refusal", "")))
            .mount(&server)
            .await;
        let claude = Claude::new(config(server.uri())).unwrap();
        let err = claude.plan(&request()).await.unwrap_err().to_string();
        assert!(err.contains("declined"), "{err}");
    }

    #[test]
    fn lines_come_out_whole() {
        let got = std::sync::Mutex::new(Vec::new());
        let push = |l: &str| got.lock().unwrap().push(l.to_string());
        let mut lines = Lines::default();
        for d in [
            "wp \"Open",
            " Notepad\"\nkey w",
            "in\r\n",
            "type \"nó",
            "tes\"\nwait 2",
        ] {
            lines.push(d, &push);
        }
        assert_eq!(got.lock().unwrap().len(), 3);
        lines.finish(&push);
        assert_eq!(
            *got.lock().unwrap(),
            ["wp \"Open Notepad\"", "key win", "type \"nótes\"", "wait 2"]
        );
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
