//! A thin client for OpenAI-compatible chat completions: OpenAI, OpenRouter, Gemini's
//! compatible endpoint, Ollama, llama.cpp `llama-server`, LM Studio, vLLM.

use std::time::Duration;

use base64::Engine as _;
use serde_json::{Value, json};
use wingmode_core::{Error, PlanReply, PlanRequest, Provider, Result, Usage};

#[derive(Debug, Clone)]
pub struct OpenAiCompatConfig {
    /// For example `https://api.openai.com/v1` or `http://localhost:11434/v1`.
    pub base_url: String,
    /// Optional for local servers.
    pub api_key: Option<String>,
    pub model: String,
    pub timeout: Duration,
}

impl OpenAiCompatConfig {
    /// Reads `WINGMODE_BASE_URL`, `WINGMODE_MODEL` and optionally `WINGMODE_API_KEY`.
    pub fn from_env() -> Result<Self> {
        Self::from_env_with_key(None)
    }

    /// As [`Self::from_env`], with `stored_key` (from the credential store) used when
    /// `WINGMODE_API_KEY` is not set.
    pub fn from_env_with_key(stored_key: Option<String>) -> Result<Self> {
        let get = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
        let base_url = get("WINGMODE_BASE_URL").ok_or_else(|| {
            Error::Other(
                "WINGMODE_BASE_URL is not set. Set it to an OpenAI-compatible endpoint, \
                 e.g. https://api.openai.com/v1 or http://localhost:11434/v1"
                    .into(),
            )
        })?;
        let model = get("WINGMODE_MODEL").ok_or_else(|| {
            Error::Other("WINGMODE_MODEL is not set. Set it to a vision-capable model id.".into())
        })?;
        let api_key = get("WINGMODE_API_KEY").or(stored_key);
        let is_local = base_url.contains("localhost") || base_url.contains("127.0.0.1");
        if api_key.is_none() && !is_local {
            return Err(Error::Other(
                "no API key: run `wingmode key set openai`, or set WINGMODE_API_KEY. \
                 It is needed for any non-local endpoint."
                    .into(),
            ));
        }
        let timeout = get("WINGMODE_TIMEOUT_SECS")
            .and_then(|s| s.parse::<u64>().ok())
            .map(Duration::from_secs)
            .unwrap_or(Duration::from_secs(90));
        Ok(Self {
            base_url,
            api_key,
            model,
            timeout,
        })
    }
}

pub struct OpenAiCompat {
    cfg: OpenAiCompatConfig,
    client: reqwest::Client,
}

impl OpenAiCompat {
    pub fn new(cfg: OpenAiCompatConfig) -> Result<Self> {
        let client = reqwest::Client::builder()
            .timeout(cfg.timeout)
            .pool_idle_timeout(Duration::from_secs(90))
            .user_agent(concat!("wingmode/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| Error::Model(e.to_string()))?;
        Ok(Self { cfg, client })
    }

    pub fn model(&self) -> &str {
        &self.cfg.model
    }

    fn body(&self, req: &PlanRequest) -> Value {
        let mut content = vec![json!({ "type": "text", "text": req.user })];
        if let Some(jpeg) = &req.image_jpeg {
            let b64 = base64::engine::general_purpose::STANDARD.encode(jpeg);
            content.push(json!({
                "type": "image_url",
                "image_url": { "url": format!("data:image/jpeg;base64,{b64}") }
            }));
        }
        json!({
            "model": self.cfg.model,
            "max_tokens": req.max_tokens,
            "temperature": 0,
            "messages": [
                { "role": "system", "content": req.system },
                { "role": "user", "content": content }
            ]
        })
    }
}

/// Pulls the reply text out of a chat completion. `content` is a string on most servers and
/// an array of parts on some.
fn reply_text(v: &Value) -> Option<String> {
    let content = v.pointer("/choices/0/message/content")?;
    match content {
        Value::String(s) => Some(s.clone()),
        Value::Array(parts) => Some(
            parts
                .iter()
                .filter_map(|p| p.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join(""),
        ),
        _ => None,
    }
}

impl Provider for OpenAiCompat {
    async fn plan(&self, req: &PlanRequest) -> Result<PlanReply> {
        let url = format!(
            "{}/chat/completions",
            self.cfg.base_url.trim_end_matches('/')
        );
        let mut http = self.client.post(&url).json(&self.body(req));
        if let Some(key) = &self.cfg.api_key {
            http = http.bearer_auth(key);
        }
        let resp = http
            .send()
            .await
            .map_err(|e| Error::Model(format!("{url}: {e}")))?;
        let status = resp.status();
        let text = resp.text().await.map_err(|e| Error::Model(e.to_string()))?;
        if !status.is_success() {
            let snippet: String = text.chars().take(400).collect();
            return Err(Error::Model(format!("{status} from {url}: {snippet}")));
        }
        let v: Value = serde_json::from_str(&text)
            .map_err(|e| Error::Model(format!("reply is not JSON: {e}")))?;
        let text = reply_text(&v)
            .ok_or_else(|| Error::Model("reply has no choices[0].message.content".into()))?;
        let usage = Usage {
            input_tokens: v
                .pointer("/usage/prompt_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            output_tokens: v
                .pointer("/usage/completion_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            cached_input_tokens: v
                .pointer("/usage/prompt_tokens_details/cached_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0),
        };
        tracing::debug!(
            input = usage.input_tokens,
            output = usage.output_tokens,
            "plan reply"
        );
        Ok(PlanReply { text, usage })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{body_partial_json, header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn provider(server: &MockServer) -> OpenAiCompat {
        OpenAiCompat::new(OpenAiCompatConfig {
            base_url: format!("{}/v1", server.uri()),
            api_key: Some("test-key".into()),
            model: "test-model".into(),
            timeout: Duration::from_secs(5),
        })
        .unwrap()
    }

    #[tokio::test]
    async fn sends_image_and_reads_reply() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .and(header("authorization", "Bearer test-key"))
            .and(body_partial_json(json!({ "model": "test-model" })))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "choices": [{ "message": { "role": "assistant", "content": "key win+r\ndone" } }],
                "usage": { "prompt_tokens": 1200, "completion_tokens": 9 }
            })))
            .expect(1)
            .mount(&server)
            .await;

        let reply = provider(&server)
            .plan(&PlanRequest {
                system: "sys".into(),
                user: "task".into(),
                image_jpeg: Some(vec![0xff, 0xd8, 0xff]),
                max_tokens: 200,
            })
            .await
            .unwrap();
        assert_eq!(reply.text, "key win+r\ndone");
        assert_eq!(
            reply.usage,
            Usage {
                input_tokens: 1200,
                output_tokens: 9,
                cached_input_tokens: 0,
            }
        );

        let received = &server.received_requests().await.unwrap()[0];
        let body: Value = serde_json::from_slice(&received.body).unwrap();
        let url = body
            .pointer("/messages/1/content/1/image_url/url")
            .unwrap()
            .as_str()
            .unwrap();
        assert!(url.starts_with("data:image/jpeg;base64,/9j/"));
    }

    #[tokio::test]
    async fn http_error_is_reported() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(401).set_body_string("{\"error\":\"bad key\"}"))
            .mount(&server)
            .await;
        let err = provider(&server)
            .plan(&PlanRequest::default())
            .await
            .unwrap_err();
        assert!(err.to_string().contains("401"), "{err}");
    }

    #[test]
    fn content_parts_are_joined() {
        let v = json!({ "choices": [{ "message": { "content": [
            { "type": "text", "text": "key " }, { "type": "text", "text": "enter" }
        ] } }] });
        assert_eq!(reply_text(&v).as_deref(), Some("key enter"));
    }
}
