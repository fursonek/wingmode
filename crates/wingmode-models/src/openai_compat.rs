//! A client for OpenAI-compatible chat completions: OpenAI, OpenRouter, Gemini's compatible
//! endpoint, Ollama, llama.cpp `llama-server`, LM Studio, vLLM, Strata, PolyStrata.
//!
//! These servers agree on the outline and differ in the details (`max_tokens` or
//! `max_completion_tokens`, whether `temperature` or `reasoning_effort` is allowed). The client
//! starts with what is right for the address, and when a server names a field it does not take,
//! drops that field and asks again.

use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use base64::Engine as _;
use serde_json::{Value, json};
use wingmode_core::{
    Error, PlanReply, PlanRequest, Provider, Result, ServiceError, Trouble, Usage,
};

use crate::catalog::{is_freellmapi, is_local, is_ollama, points_in_thousandths};
use crate::lines::{Lines, answer};

/// Reasoning counts against the reply's limit, so a model that thinks gets at least this much.
const MIN_THINKING_TOKENS: u32 = 4096;

/// How long a list of models may take.
const LIST_PATIENCE: Duration = Duration::from_secs(8);

#[derive(Debug, Clone)]
pub struct OpenAiCompatConfig {
    /// The service's name, for messages to the person.
    pub name: String,
    /// For example `https://api.openai.com/v1` or `http://localhost:11434/v1`.
    pub base_url: String,
    /// Optional for local servers.
    pub api_key: Option<String>,
    pub model: String,
    /// `low`, `medium` or `high`, for models that think.
    pub effort: String,
    pub timeout: Duration,
}

/// The service is there, but did not answer in time.
fn is_slow(e: &reqwest::Error) -> bool {
    e.is_timeout() && !e.is_connect()
}

/// What to call a service known only by its address.
pub fn host_name(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    rest.split('/').next().unwrap_or(rest).to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Effort {
    None,
    /// `reasoning_effort: "low"`
    Flat,
    /// `reasoning: {"effort": "low"}`
    Nested,
}

/// Which optional fields go into a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Shape {
    /// `max_completion_tokens` instead of `max_tokens`.
    completion_tokens: bool,
    temperature: bool,
    effort: Effort,
    /// Ask for the screenshot to be read at its own size.
    detail: bool,
    /// Ask for the token count at the end of a stream.
    stream_usage: bool,
}

impl Shape {
    /// What each service documents.
    fn for_url(url: &str) -> Self {
        let base = Self {
            completion_tokens: false,
            temperature: false,
            effort: Effort::Flat,
            detail: false,
            stream_usage: true,
        };
        if url.contains("api.openai.com") {
            Self {
                completion_tokens: true,
                detail: true,
                ..base
            }
        } else if url.contains("openrouter.ai") {
            Self {
                effort: Effort::Nested,
                ..base
            }
        } else if url.contains("googleapis.com") {
            base
        } else {
            Self {
                temperature: true,
                ..base
            }
        }
    }

    /// The shape without the field that `complaint` (a 400's body) is about, or `None` when it
    /// is about something else. Every answer has fewer fields left to drop, so asking again ends.
    fn without(mut self, complaint: &str) -> Option<Self> {
        let c = complaint.to_ascii_lowercase();
        if !self.completion_tokens && c.contains("max_completion_tokens") {
            self.completion_tokens = true;
        } else if self.temperature && c.contains("temperature") {
            self.temperature = false;
        } else if self.effort != Effort::None
            && ["reasoning", "thinking", "effort"]
                .iter()
                .any(|w| c.contains(w))
        {
            self.effort = Effort::None;
        } else if self.detail && c.contains("detail") {
            self.detail = false;
        } else if self.stream_usage && c.contains("stream_options") {
            self.stream_usage = false;
        } else {
            return None;
        }
        Some(self)
    }
}

/// A model that a server offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Served {
    pub id: String,
    /// Whether it reads pictures. Most servers do not say.
    pub sees: Option<bool>,
    /// This is only another name for that model.
    pub alias_of: Option<String>,
}

impl Served {
    /// One entry of a model list, unless it is something that does not write text.
    fn read(v: &Value) -> Option<Self> {
        let takes = |way: &str, what: &str| {
            let kinds = v.pointer(way)?.as_array()?;
            Some(kinds.iter().any(|k| k.as_str() == Some(what)))
        };
        if takes("/architecture/output_modalities", "text") == Some(false) {
            return None;
        }
        let id = v.get("id")?.as_str()?;
        Some(Self {
            // Gemini prefixes its ids.
            id: id.strip_prefix("models/").unwrap_or(id).to_string(),
            sees: takes("/architecture/input_modalities", "image"),
            alias_of: v.get("alias_of").and_then(Value::as_str).map(Into::into),
        })
    }
}

/// Which model really answers when a server that has `served` is asked for `asked`. Servers
/// with one model loaded answer with that one, whatever the request says.
pub fn answering<'a>(served: &'a [Served], asked: &'a str) -> &'a str {
    if let Some(m) = served.iter().find(|m| m.id == asked) {
        return m.alias_of.as_deref().unwrap_or(&m.id);
    }
    let mut own = served.iter().filter(|m| m.alias_of.is_none());
    match (own.next(), own.next()) {
        (Some(only), None) => &only.id,
        _ => asked,
    }
}

pub struct OpenAiCompat {
    cfg: OpenAiCompatConfig,
    /// The model that answers, when it is not the one in the settings.
    served: OnceLock<String>,
    client: reqwest::Client,
    local: bool,
    shape: Mutex<Shape>,
}

impl OpenAiCompat {
    pub fn new(mut cfg: OpenAiCompatConfig) -> Result<Self> {
        cfg.base_url = cfg.base_url.trim().trim_end_matches('/').to_string();
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(12))
            // A streamed reply may run long; what matters is that bytes keep coming. The idle
            // limit catches a stalled server, the overall cap a runaway one.
            .read_timeout(cfg.timeout)
            .timeout(cfg.timeout * 4)
            .pool_idle_timeout(Duration::from_secs(90))
            // Pictures of the screen go to the address the person chose and nowhere else.
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("wingmode/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| Error::Model(e.to_string()))?;
        Ok(Self {
            local: is_local(&cfg.base_url),
            shape: Mutex::new(Shape::for_url(&cfg.base_url)),
            served: OnceLock::new(),
            cfg,
            client,
        })
    }

    pub fn model(&self) -> &str {
        self.served.get().unwrap_or(&self.cfg.model)
    }

    /// Finds out which model a local server really runs. How a model points at the screen goes
    /// by its name, so a wrong name means wrong clicks. Ollama needs no asking: it refuses a
    /// model it does not have.
    pub async fn settle(&self) {
        if !self.local || is_ollama(&self.cfg.base_url) || is_freellmapi(&self.cfg.base_url) {
            return;
        }
        // Whatever goes wrong here goes wrong again with the first request, which says so.
        let Ok(served) = self.list_models().await else {
            return;
        };
        let real = answering(&served, &self.cfg.model);
        if real != self.cfg.model {
            tracing::info!(
                asked = self.cfg.model,
                real,
                "the server runs another model"
            );
            let _ = self.served.set(real.to_string());
        }
    }

    pub fn name(&self) -> &str {
        &self.cfg.name
    }

    pub fn base_url(&self) -> &str {
        &self.cfg.base_url
    }

    fn shape(&self) -> Shape {
        *self.shape.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn body(&self, req: &PlanRequest, stream: bool, shape: Shape) -> Value {
        // The screenshot first: the task text after it is read with the picture in view.
        let mut content = Vec::with_capacity(2);
        if let Some(jpeg) = &req.image_jpeg {
            let b64 = base64::engine::general_purpose::STANDARD.encode(jpeg);
            let mut url = json!({ "url": format!("data:image/jpeg;base64,{b64}") });
            if shape.detail {
                // A picture the service shrinks moves every point the model gives.
                url["detail"] = json!("original");
            }
            content.push(json!({ "type": "image_url", "image_url": url }));
        }
        content.push(json!({ "type": "text", "text": req.user }));
        let mut body = json!({
            "model": self.model(),
            "messages": [
                { "role": "system", "content": req.system },
                { "role": "user", "content": content }
            ]
        });
        let limit = match shape.effort {
            Effort::None => req.max_tokens,
            Effort::Flat | Effort::Nested => req.max_tokens.max(MIN_THINKING_TOKENS),
        };
        let field = if shape.completion_tokens {
            "max_completion_tokens"
        } else {
            "max_tokens"
        };
        body[field] = json!(limit);
        if shape.temperature {
            body["temperature"] = json!(0);
        }
        // A model on the person's own computer is quickest when it does not think first.
        let effort = match self.cfg.effort.as_str() {
            "" | "low" if self.local => "none",
            "" => "low",
            e => e,
        };
        match shape.effort {
            Effort::None => {}
            Effort::Flat => body["reasoning_effort"] = json!(effort),
            Effort::Nested => body["reasoning"] = json!({ "effort": effort }),
        }
        if stream {
            body["stream"] = json!(true);
            if shape.stream_usage {
                body["stream_options"] = json!({ "include_usage": true });
            }
        }
        body
    }

    /// Sends the request, dropping fields the server does not take, and returns its answer or
    /// what went wrong.
    async fn send(&self, req: &PlanRequest, stream: bool) -> Result<reqwest::Response> {
        let url = format!("{}/chat/completions", self.cfg.base_url);
        loop {
            let shape = self.shape();
            let mut http = self.client.post(&url).json(&self.body(req, stream, shape));
            if let Some(key) = &self.cfg.api_key {
                http = http.bearer_auth(key);
            }
            let resp = http.send().await.map_err(|e| self.network(e))?;
            let status = resp.status();
            if status.is_success() {
                return Ok(resp);
            }
            let text = resp.text().await.unwrap_or_default();
            if matches!(status.as_u16(), 400 | 422)
                && let Some(less) = shape.without(&text)
            {
                tracing::debug!(?less, "the server does not take a field, asking without it");
                *self.shape.lock().unwrap_or_else(|e| e.into_inner()) = less;
                continue;
            }
            return Err(self.refusal(status.as_u16(), &text).into());
        }
    }

    fn network(&self, e: reqwest::Error) -> Error {
        // Without the address: a key can hide in one, and it says nothing to the person.
        let e = e.without_url();
        let slow = is_slow(&e);
        if slow && !self.local {
            return ServiceError::slow(&self.cfg.name, chain(&e)).into();
        }
        let trouble = ServiceError::new(&self.cfg.name, Trouble::Unreachable, chain(&e));
        if !self.local {
            return trouble.into();
        }
        let at = &self.cfg.base_url;
        trouble
            .say(if slow {
                format!(
                    "The model at {at} took too long to answer. Try a smaller model, or give it more time in Settings, under Flight."
                )
            } else {
                let what = if is_ollama(at) {
                    "Ollama (or your model server)"
                } else {
                    "your model server"
                };
                format!("Nothing answers at {at}. Start {what} and try again.")
            })
            .into()
    }

    /// What an error status means.
    fn refusal(&self, status: u16, body: &str) -> ServiceError {
        let said = error_message(body);
        let l = body.to_ascii_lowercase();
        let has = |words: &[&str]| words.iter().any(|w| l.contains(w));
        let blind = has(&["image", "vision", "multimodal", "mmproj"])
            && has(&[
                "support",
                "not allowed",
                "unsupported",
                "invalid content type",
                "started without",
            ]);
        let trouble = match status {
            401 | 403 if has(&["quota", "billing"]) => Trouble::Credit,
            401 | 403 => Trouble::Key,
            400 if has(&["api key not valid", "api_key_invalid", "invalid api key"]) => {
                Trouble::Key
            }
            402 => Trouble::Credit,
            429 if has(&["insufficient_quota", "billing", "credit"]) => Trouble::Credit,
            429 => Trouble::RateLimit,
            404 => Trouble::Model,
            400 | 422 | 500 if blind => Trouble::Model,
            408 | 409 | 425 | 500..=599 => Trouble::Busy,
            _ => Trouble::Rejected,
        };
        let detail = format!("HTTP {status}: {said}");
        let e = ServiceError::new(&self.cfg.name, trouble, &detail);
        let (name, model) = (&self.cfg.name, self.model());
        match trouble {
            Trouble::Model if blind => e.say(format!(
                "{model} cannot see pictures. Pick a model with vision in Settings."
            )),
            Trouble::Model if is_ollama(&self.cfg.base_url) => e.say(format!(
                "{model} is not on this computer yet. Run `ollama pull {model}`, then try again."
            )),
            Trouble::Model if self.local => e.say(format!(
                "The server at {} does not run {model}. Pick one it has in Settings. It said: {said}",
                self.cfg.base_url
            )),
            Trouble::Model => e.say(format!(
                "{name} has no model called {model} for this key. Pick another in Settings."
            )),
            Trouble::Rejected => e.say(format!("{name} did not accept the request: {said}")),
            _ => e,
        }
    }

    fn parse_reply(&self, text: &str) -> Result<PlanReply> {
        let v: Value = serde_json::from_str(text)
            .map_err(|e| Error::Model(format!("reply is not JSON: {e}")))?;
        // OpenRouter reports some failures inside a 200.
        if let Some(e) = v.get("error").filter(|e| !e.is_null()) {
            return Err(self.error_inside(e));
        }
        let text = reply_text(&v)
            .ok_or_else(|| Error::Model("reply has no choices[0].message.content".into()))?;
        let usage = parse_usage(&v);
        tracing::debug!(
            input = usage.input_tokens,
            output = usage.output_tokens,
            "plan reply"
        );
        Ok(PlanReply {
            text: answer(&text),
            usage,
        })
    }

    /// An error object that came inside a successful response.
    fn error_inside(&self, e: &Value) -> Error {
        let code = e
            .get("code")
            .and_then(|c| c.as_u64().or_else(|| c.as_str()?.parse().ok()))
            .filter(|c| (400..600).contains(c))
            .unwrap_or(500) as u16;
        self.refusal(code, &json!({ "error": e }).to_string())
            .into()
    }

    /// Asks the service whether the key and the model work, with the smallest question there is.
    pub async fn test_key(&self) -> Result<()> {
        let req = PlanRequest {
            system: "Reply with: done".into(),
            user: "ping".into(),
            image_jpeg: None,
            max_tokens: 16,
        };
        self.plan(&req).await.map(|_| ())
    }

    fn models_request(&self, patience: Duration) -> reqwest::RequestBuilder {
        let url = if is_freellmapi(&self.cfg.base_url) {
            format!(
                "{}/models?supports_vision=true&execution_status=ready",
                self.cfg.base_url
            )
        } else {
            format!("{}/models", self.cfg.base_url)
        };
        let http = self.client.get(url).timeout(patience);
        match &self.cfg.api_key {
            Some(key) => http.bearer_auth(key),
            None => http,
        }
    }

    /// The models the server has that can work with Wingmode (chat + vision, excluding
    /// embeddings, audio, image generation and moderation).
    pub async fn list_models(&self) -> Result<Vec<Served>> {
        self.list_models_within(LIST_PATIENCE).await
    }

    pub(crate) async fn list_models_within(&self, patience: Duration) -> Result<Vec<Served>> {
        let failed = |e: reqwest::Error| {
            if !is_slow(&e) {
                return self.network(e);
            }
            // More time for answers would not help here.
            let at = &self.cfg.base_url;
            ServiceError::new(&self.cfg.name, Trouble::Unreachable, chain(&e.without_url()))
                .say(format!(
                    "The server at {at} took too long to say which models it has. It may still be starting."
                ))
                .into()
        };
        let resp = self.models_request(patience).send().await.map_err(failed)?;
        let status = resp.status();
        let text = resp.text().await.map_err(failed)?;
        if !status.is_success() {
            return Err(self.refusal(status.as_u16(), &text).into());
        }
        let v: Value = serde_json::from_str(&text)
            .map_err(|e| Error::Model(format!("the model list is not JSON: {e}")))?;
        let only_compatible = is_freellmapi(&self.cfg.base_url);
        let mut served: Vec<Served> = v
            .get("data")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|m| {
                let s = Served::read(m)?;
                (!only_compatible || is_compatible_model(m, &s.id)).then_some(s)
            })
            .collect();
        served.sort_unstable_by(|a, b| a.id.cmp(&b.id));
        Ok(served)
    }
}

/// Keeps only models compatible with Wingmode's chat + screenshot planner. Uses server
/// metadata when present, and drops clearly non-chat model families by id.
fn is_compatible_model(m: &Value, id: &str) -> bool {
    const BAD_KINDS: [&str; 14] = [
        "embedding",
        "embeddings",
        "audio",
        "speech",
        "tts",
        "stt",
        "transcription",
        "image",
        "image_generation",
        "video",
        "moderation",
        "rerank",
        "reranker",
        "realtime",
    ];
    for field in ["type", "task", "mode"] {
        if let Some(s) = m.get(field).and_then(Value::as_str)
            && BAD_KINDS.contains(&s.to_ascii_lowercase().as_str())
        {
            return false;
        }
    }
    if m.get("supports_vision").and_then(Value::as_bool) == Some(false) {
        return false;
    }
    if let Some(caps) = m.get("capabilities").and_then(Value::as_object)
        && (caps.get("vision").and_then(Value::as_bool) == Some(false)
            || caps.get("chat").and_then(Value::as_bool) == Some(false))
    {
        return false;
    }
    if let Some(status) = m.get("execution_status").and_then(Value::as_str)
        && !status.eq_ignore_ascii_case("ready")
    {
        return false;
    }
    let has_modality = |arr: &Value, wanted: &str| {
        let Some(items) = arr.as_array() else {
            return true;
        };
        if items.is_empty() {
            return true;
        }
        items
            .iter()
            .any(|v| v.as_str().is_some_and(|s| s.eq_ignore_ascii_case(wanted)))
    };
    if let Some(arch) = m.get("architecture") {
        if let Some(input) = arch.get("input_modalities")
            && !has_modality(input, "image")
        {
            return false;
        }
        if let Some(output) = arch.get("output_modalities")
            && !has_modality(output, "text")
        {
            return false;
        }
    }
    if let Some(input) = m.get("input_modalities")
        && !has_modality(input, "image")
    {
        return false;
    }
    if let Some(output) = m.get("output_modalities")
        && !has_modality(output, "text")
    {
        return false;
    }

    let lower = id.to_ascii_lowercase();
    const BAD_IDS: [&str; 29] = [
        "embed",
        "bge-",
        "e5-",
        "gte-",
        "whisper",
        "tts",
        "kokoro",
        "piper",
        "bark",
        "parakeet",
        "orpheus",
        "playai",
        "transcribe",
        "realtime",
        "audio-preview",
        "dall-e",
        "imagen",
        "flux",
        "sdxl",
        "stable-diffusion",
        "midjourney",
        "recraft",
        "ideogram",
        "rerank",
        "moderation",
        "safeguard",
        "prompt-guard",
        "llama-guard",
        "classifier",
    ];
    !BAD_IDS.iter().any(|bad| lower.contains(bad))
}

/// An error with its causes: "error sending request" alone says nothing.
fn chain(e: &dyn std::error::Error) -> String {
    let mut s = e.to_string();
    let mut next = e.source();
    while let Some(c) = next {
        let text = c.to_string();
        if !s.contains(&text) {
            s.push_str(": ");
            s.push_str(&text);
        }
        next = c.source();
    }
    s
}

/// The message inside an error body, or the start of the body.
fn error_message(body: &str) -> String {
    let v: Option<Value> = serde_json::from_str(body).ok();
    let v = match &v {
        // Gemini wraps its error in a list.
        Some(Value::Array(a)) => a.first(),
        v => v.as_ref(),
    };
    let said = v
        .and_then(|v| {
            v.pointer("/error/message")
                .or_else(|| v.get("error"))
                .or_else(|| v.get("message"))
                .or_else(|| v.get("detail"))
        })
        .and_then(Value::as_str)
        .unwrap_or(body);
    let line = said.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.is_empty() {
        return "no explanation".into();
    }
    line.chars().take(300).collect()
}

fn parse_usage(v: &Value) -> Usage {
    let n = |p: &str| v.pointer(p).and_then(Value::as_u64).unwrap_or(0);
    Usage {
        input_tokens: n("/usage/prompt_tokens"),
        output_tokens: n("/usage/completion_tokens"),
        cached_input_tokens: n("/usage/prompt_tokens_details/cached_tokens"),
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

/// What has arrived of a streamed reply.
#[derive(Default)]
struct Sse {
    /// Text that is not a whole event line yet.
    buf: String,
    lines: Lines,
    full: String,
    usage: Usage,
    done: bool,
    error: Option<Value>,
}

impl Sse {
    fn push(&mut self, text: &str, on_line: &(dyn Fn(&str) + Sync)) {
        self.buf.push_str(text);
        while let Some(nl) = self.buf.find('\n') {
            let line: String = self.buf.drain(..=nl).collect();
            self.event(line.trim(), on_line);
        }
    }

    fn event(&mut self, line: &str, on_line: &(dyn Fn(&str) + Sync)) {
        let Some(data) = line.strip_prefix("data:").map(str::trim) else {
            return;
        };
        if data == "[DONE]" {
            self.done = true;
            return;
        }
        let Ok(v) = serde_json::from_str::<Value>(data) else {
            return;
        };
        if let Some(e) = v.get("error").filter(|e| !e.is_null()) {
            self.error = Some(e.clone());
        }
        if v.get("usage").is_some_and(|u| !u.is_null()) {
            self.usage = parse_usage(&v);
        }
        if let Some(d) = v
            .pointer("/choices/0/delta/content")
            .and_then(Value::as_str)
        {
            self.full.push_str(d);
            self.lines.push(d, on_line);
        }
    }
}

impl Provider for OpenAiCompat {
    fn points_in_thousandths(&self) -> bool {
        points_in_thousandths(self.model())
    }

    fn warm(&self) -> impl Future<Output = ()> + Send + 'static {
        let http = self.models_request(LIST_PATIENCE);
        async move {
            let t = std::time::Instant::now();
            let ok = http.send().await.is_ok();
            tracing::debug!(ms = t.elapsed().as_millis() as u64, ok, "connection warmed");
        }
    }

    async fn plan(&self, req: &PlanRequest) -> Result<PlanReply> {
        let resp = self.send(req, false).await?;
        let text = resp.text().await.map_err(|e| self.network(e))?;
        self.parse_reply(&text)
    }

    async fn plan_streaming(
        &self,
        req: &PlanRequest,
        on_line: &(dyn Fn(&str) + Sync),
    ) -> Result<PlanReply> {
        let mut resp = self.send(req, true).await?;
        let is_sse = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|h| h.to_str().ok())
            .is_some_and(|ct| ct.contains("text/event-stream"));
        if !is_sse {
            let text = resp.text().await.map_err(|e| self.network(e))?;
            let reply = self.parse_reply(&text)?;
            for line in reply.text.lines() {
                on_line(line);
            }
            return Ok(reply);
        }
        let mut raw = Vec::new();
        let mut sse = Sse::default();
        while !sse.done {
            let Some(chunk) = resp.chunk().await.map_err(|e| self.network(e))? else {
                break;
            };
            raw.extend_from_slice(&chunk);
            // Keep a character cut in two for the next chunk.
            let valid = match std::str::from_utf8(&raw) {
                Ok(t) => t.len(),
                Err(e) if e.error_len().is_some() => {
                    return Err(Error::Model("invalid UTF-8 in the reply".into()));
                }
                Err(e) => e.valid_up_to(),
            };
            let text = String::from_utf8_lossy(&raw[..valid]).into_owned();
            raw.drain(..valid);
            sse.push(&text, on_line);
            if let Some(e) = &sse.error {
                return Err(self.error_inside(e));
            }
        }
        // A last event without its line break.
        let rest = std::mem::take(&mut sse.buf);
        sse.event(rest.trim(), on_line);
        if let Some(e) = &sse.error {
            return Err(self.error_inside(e));
        }
        sse.lines.finish(on_line);
        Ok(PlanReply {
            text: answer(&sse.full),
            usage: sse.usage,
        })
    }
}

#[cfg(test)]
mod tests;
