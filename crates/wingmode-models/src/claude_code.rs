//! Claude on the person's own subscription, through the Claude Code installed and signed in on
//! this computer. Wingmode never sees the sign-in: it starts `claude`, writes the question to it
//! and reads the answer.
//!
//! One process per step, so a step carries no earlier screenshots along. Starting one takes a
//! moment, so the next one is started ahead of time and waits for its question.

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use base64::Engine as _;
use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::time::timeout;
use wingmode_core::{
    Error, PlanReply, PlanRequest, Provider, Result, ServiceError, Trouble, Usage,
};

use crate::lines::{Lines, answer};
use crate::prompt::SYSTEM;

/// The service's name in messages to the person.
const NAME: &str = "Claude";
const SIGN_IN: &str = "Claude Code is not signed in to a Claude subscription. Run `claude auth login` in a terminal, then try again.";
/// How long `claude auth status` may take. It asks nobody.
const STATUS_PATIENCE: Duration = Duration::from_secs(20);

pub struct ClaudeCode {
    model: String,
    effort: String,
    timeout: Duration,
    /// Started ahead of time, waiting for a question.
    next: Arc<Mutex<Option<Child>>>,
}

/// The native installer's place, which the path of a program started at sign-in may lack, or
/// whatever `claude` is on the path.
// shortcut: npm's `claude.cmd` is not found, use the native installer until someone needs it
fn program() -> PathBuf {
    let exe = format!("claude{}", std::env::consts::EXE_SUFFIX);
    std::env::home_dir()
        .map(|h| h.join(".local").join("bin").join(&exe))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| exe.into())
}

/// Variables that would send the question to a paid API or another service instead.
fn is_rerouting(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    name.starts_with("ANTHROPIC_") || name.starts_with("CLAUDE_CODE_USE_")
}

fn command() -> Command {
    let mut cmd = Command::new(program());
    for (name, _) in std::env::vars_os() {
        if name.to_str().is_some_and(is_rerouting) {
            cmd.env_remove(name);
        }
    }
    cmd.current_dir(std::env::temp_dir())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    /// `CREATE_NO_WINDOW`: no console window pops up.
    #[cfg(windows)]
    const NO_WINDOW: u32 = 0x0800_0000;
    #[cfg(windows)]
    cmd.creation_flags(NO_WINDOW);
    cmd
}

fn not_started(e: &std::io::Error) -> Error {
    if e.kind() == std::io::ErrorKind::NotFound {
        return ServiceError::new(NAME, Trouble::Key, e.to_string())
            .say("Claude Code is not installed. Get the Windows installer at claude.com/claude-code and sign in, or pick another service in Settings.")
            .into();
    }
    Error::Model(format!("Claude Code did not start: {e}"))
}

/// Starts a Claude Code that can only answer: no tools, no MCP servers, and none of the person's
/// own instructions, hooks or plugins.
fn start(model: &str, effort: &str) -> Result<Child> {
    command()
        .args(["-p", "--verbose", "--include-partial-messages"])
        .args(["--input-format", "stream-json"])
        .args(["--output-format", "stream-json"])
        .args(["--safe-mode", "--strict-mcp-config", "--tools", ""])
        .arg("--no-session-persistence")
        .args(["--model", model, "--effort", effort])
        .args(["--system-prompt", SYSTEM])
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| not_started(&e))
}

/// The question as one line of Claude Code's input, the picture first. What a flight adds to the
/// shared system prompt (its tools) goes along here: the process started before it was known, and
/// a long list would not fit on a Windows command line.
fn question(req: &PlanRequest) -> String {
    let mut content = Vec::with_capacity(3);
    let own = req.system.strip_prefix(SYSTEM).unwrap_or(&req.system);
    if !own.trim().is_empty() {
        content.push(json!({"type": "text", "text": own}));
    }
    if let Some(jpeg) = &req.image_jpeg {
        let data = base64::engine::general_purpose::STANDARD.encode(jpeg);
        content.push(json!({"type": "image", "source":
            {"type": "base64", "media_type": "image/jpeg", "data": data}}));
    }
    content.push(json!({"type": "text", "text": req.user}));
    let mut line =
        json!({"type": "user", "message": {"role": "user", "content": content}}).to_string();
    line.push('\n');
    line
}

/// What a failed answer means for the person. `code` is Claude Code's word for it.
fn trouble(model: &str, code: &str, detail: &str) -> Error {
    let trouble = match code {
        "authentication_failed" | "oauth_org_not_allowed" => Trouble::Key,
        "billing_error" => Trouble::Credit,
        // The plan's limit. Asking again a moment later does not help, so it is not `RateLimit`.
        "rate_limit" => Trouble::Credit,
        "overloaded" | "server_error" => Trouble::Busy,
        "model_not_found" => Trouble::Model,
        _ => Trouble::Rejected,
    };
    let e = ServiceError::new(NAME, trouble, detail);
    match trouble {
        Trouble::Key => e.say(SIGN_IN),
        Trouble::Credit => e.say(format!(
            "Your Claude plan did not allow this step: {detail}"
        )),
        Trouble::Model => e.say(format!(
            "{model} is not part of your Claude plan. Pick another model in Settings."
        )),
        _ => e,
    }
    .into()
}

/// Reads Claude Code's output up to the result. `None` when it ends without one.
async fn read(
    out: impl AsyncBufRead + Unpin,
    model: &str,
    on_line: &(dyn Fn(&str) + Sync),
) -> Result<Option<PlanReply>> {
    let broken = |e: std::io::Error| Error::Model(format!("reading from Claude Code: {e}"));
    let mut out = out.lines();
    let mut lines = Lines::default();
    let mut wrote = false;
    let mut code = String::new();
    while let Some(line) = out.next_line().await.map_err(broken)? {
        let Ok(e) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let word = |p: &str| e.pointer(p).and_then(Value::as_str).unwrap_or_default();
        match word("/type") {
            // Anything but "none" is an API key from somewhere, which costs money.
            "system" if word("/subtype") == "init" && word("/apiKeySource") != "none" => {
                return Err(ServiceError::new(NAME, Trouble::Key, word("/apiKeySource"))
                    .say("Claude Code is set up with an API key, not a subscription. Run `claude auth login` in a terminal and pick your Claude account.")
                    .into());
            }
            "stream_event" => match word("/event/type") {
                // Claude Code asks again by itself when an answer breaks off. What was written
                // so far may be done already, so doing the second answer too would repeat it.
                "message_start" if wrote => {
                    return Err(ServiceError::new(NAME, Trouble::Busy, "asked twice").into());
                }
                "content_block_delta" if word("/event/delta/type") == "text_delta" => {
                    wrote = true;
                    lines.push(word("/event/delta/text"), on_line);
                }
                _ => {}
            },
            "assistant" if !word("/error").is_empty() => code = word("/error").into(),
            "result" => {
                let text = word("/result");
                if word("/stop_reason") == "refusal" {
                    return Err(ServiceError::new(NAME, Trouble::Refused, text).into());
                }
                if word("/subtype") != "success" || e["is_error"] != json!(false) {
                    return Err(trouble(model, &code, text));
                }
                lines.finish(on_line);
                let tokens = |name: &str| e["usage"][name].as_u64().unwrap_or(0);
                let cached = tokens("cache_read_input_tokens");
                return Ok(Some(PlanReply {
                    text: answer(text),
                    usage: Usage {
                        input_tokens: tokens("input_tokens")
                            + cached
                            + tokens("cache_creation_input_tokens"),
                        output_tokens: tokens("output_tokens"),
                        cached_input_tokens: cached,
                    },
                }));
            }
            _ => {}
        }
    }
    Ok(None)
}

/// Whether `claude auth status` tells of a subscription.
fn has_subscription(status: &[u8]) -> bool {
    serde_json::from_slice::<Value>(status).is_ok_and(|s| {
        s["loggedIn"] == json!(true)
            && matches!(s["authMethod"].as_str(), Some("claude.ai" | "oauth_token"))
    })
}

impl ClaudeCode {
    pub fn new(model: String, effort: String, timeout: Duration) -> Self {
        Self {
            model,
            effort,
            timeout,
            next: Arc::default(),
        }
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    /// Checks that Claude Code is there and signed in, without asking the model.
    pub async fn check_credentials(&self) -> Result<()> {
        let mut cmd = command();
        cmd.args(["auth", "status"]);
        let out = timeout(STATUS_PATIENCE, cmd.output())
            .await
            .map_err(|_| ServiceError::slow("Claude Code", "auth status"))?
            .map_err(|e| not_started(&e))?;
        if has_subscription(&out.stdout) {
            return Ok(());
        }
        Err(ServiceError::new(NAME, Trouble::Key, "no subscription")
            .say(SIGN_IN)
            .into())
    }

    /// Asks one tiny question.
    pub async fn test_key(&self) -> Result<()> {
        self.check_credentials().await?;
        self.plan(&PlanRequest {
            user: "Reply with done.".into(),
            ..PlanRequest::default()
        })
        .await
        .map(|_| ())
    }

    async fn ask(&self, req: &PlanRequest, on_line: &(dyn Fn(&str) + Sync)) -> Result<PlanReply> {
        let waiting = self
            .next
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            // It may have ended while it waited.
            .and_then(|mut c| matches!(c.try_wait(), Ok(None)).then_some(c));
        let mut child = match waiting {
            Some(c) => c,
            None => start(&self.model, &self.effort)?,
        };
        if let Some(mut stdin) = child.stdin.take()
            && let Err(e) = stdin.write_all(question(req).as_bytes()).await
        {
            // It ended early: what it wrote says why.
            tracing::debug!("writing to Claude Code: {e}");
        }
        let out = child.stdout.take().expect("stdout is piped");
        if let Some(reply) = read(BufReader::new(out), &self.model, on_line).await? {
            return Ok(reply);
        }
        let mut said = String::new();
        if let Some(mut err) = child.stderr.take() {
            let _ = err.read_to_string(&mut said).await;
        }
        Err(Error::Model(format!(
            "Claude Code ended without an answer. {}",
            said.trim()
        )))
    }
}

impl Provider for ClaudeCode {
    /// Starts the Claude Code that will get the next question.
    fn warm(&self) -> impl Future<Output = ()> + Send + 'static {
        let (model, effort) = (self.model.clone(), self.effort.clone());
        let next = self.next.clone();
        async move {
            let mut next = next.lock().unwrap_or_else(PoisonError::into_inner);
            if next.is_none() {
                *next = start(&model, &effort).ok();
            }
        }
    }

    async fn plan(&self, req: &PlanRequest) -> Result<PlanReply> {
        self.plan_streaming(req, &|_| {}).await
    }

    async fn plan_streaming(
        &self,
        req: &PlanRequest,
        on_line: &(dyn Fn(&str) + Sync),
    ) -> Result<PlanReply> {
        let reply = timeout(self.timeout, self.ask(req, on_line))
            .await
            .map_err(|_| ServiceError::slow(NAME, "no result"))??;
        self.warm().await;
        Ok(reply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const INIT: &str = r#"{"type":"system","subtype":"init","apiKeySource":"none"}"#;
    const START: &str = r#"{"type":"stream_event","event":{"type":"message_start"}}"#;
    const DELTA: &str = r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"key win\ndo"}}}"#;
    const DELTA_2: &str = r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"ne"}}}"#;
    const THOUGHT: &str = r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"thinking_delta","thinking":"click e1\n"}}}"#;
    const DONE: &str = r#"{"type":"result","subtype":"success","is_error":false,"stop_reason":"end_turn","result":"key win\ndone","usage":{"input_tokens":2,"cache_creation_input_tokens":98,"cache_read_input_tokens":900,"output_tokens":12}}"#;

    /// The answer to `events`, and the lines handed over on the way.
    async fn answer_to(events: &[&str]) -> (Result<Option<PlanReply>>, Vec<String>) {
        let got = Mutex::new(Vec::new());
        let on = |l: &str| got.lock().unwrap().push(l.to_string());
        let text = events.join("\n");
        let r = read(text.as_bytes(), "haiku", &on).await;
        (r, got.into_inner().unwrap())
    }

    #[tokio::test]
    async fn lines_arrive_and_the_tokens_are_counted() {
        let (r, lines) = answer_to(&[INIT, START, THOUGHT, "not json", DELTA, DELTA_2, DONE]).await;
        assert_eq!(lines, ["key win", "done"]);
        let r = r.unwrap().unwrap();
        assert_eq!(r.text, "key win\ndone");
        let u = r.usage;
        assert_eq!(
            (u.input_tokens, u.cached_input_tokens, u.output_tokens),
            (1000, 900, 12)
        );
        assert!(answer_to(&[INIT, START]).await.0.unwrap().is_none());
    }

    #[tokio::test]
    async fn an_api_key_is_never_used() {
        let init = INIT.replace("none", "ANTHROPIC_API_KEY");
        let (r, lines) = answer_to(&[&init, START, DELTA, DELTA_2, DONE]).await;
        assert_eq!(r.unwrap_err().trouble(), Some(Trouble::Key));
        assert!(lines.is_empty());
        for name in [
            "ANTHROPIC_API_KEY",
            "anthropic_base_url",
            "CLAUDE_CODE_USE_BEDROCK",
        ] {
            assert!(is_rerouting(name), "{name}");
        }
        assert!(!is_rerouting("PATH") && !is_rerouting("CLAUDE_CODE_OAUTH_TOKEN"));
    }

    #[tokio::test]
    async fn a_second_answer_is_not_acted_on() {
        let (r, lines) = answer_to(&[INIT, START, DELTA, START, DELTA, DELTA_2, DONE]).await;
        assert_eq!(r.unwrap_err().trouble(), Some(Trouble::Busy));
        assert_eq!(lines, ["key win"]);
        // Nothing was written the first time: the second is the answer.
        let (r, _) = answer_to(&[INIT, START, START, DELTA, DELTA_2, DONE]).await;
        assert!(r.is_ok());
    }

    #[tokio::test]
    async fn errors_say_what_to_do() {
        for (code, kind, words) in [
            ("authentication_failed", Trouble::Key, "claude auth login"),
            ("model_not_found", Trouble::Model, "Pick another model"),
            ("rate_limit", Trouble::Credit, "resets 3pm"),
            ("overloaded", Trouble::Busy, "busy"),
            ("", Trouble::Rejected, "resets 3pm"),
        ] {
            let said = format!(r#"{{"type":"assistant","error":"{code}"}}"#);
            let result = r#"{"type":"result","subtype":"success","is_error":true,"result":"Limit reached, resets 3pm"}"#;
            let e = answer_to(&[INIT, &said, result]).await.0.unwrap_err();
            assert_eq!(e.trouble(), Some(kind), "{code}");
            assert!(e.to_string().contains(words), "{e}");
        }
    }

    #[test]
    fn the_question_has_the_tools_and_the_picture() {
        let req = PlanRequest {
            system: format!("{SYSTEM}\ntools: files.read"),
            user: "Task: x".into(),
            image_jpeg: Some(vec![0xff, 0xd8, 0xff]),
            max_tokens: 400,
        };
        let line = question(&req);
        assert_eq!(line.matches('\n').count(), 1);
        let v: Value = serde_json::from_str(&line).unwrap();
        let c = &v["message"]["content"];
        assert_eq!(c[0]["text"], "\ntools: files.read");
        assert_eq!(c[1]["source"]["media_type"], "image/jpeg");
        assert_eq!(c[2]["text"], "Task: x");
        let plain = question(&PlanRequest {
            system: SYSTEM.into(),
            image_jpeg: None,
            ..req
        });
        let v: Value = serde_json::from_str(&plain).unwrap();
        assert_eq!(v["message"]["content"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn only_a_subscription_counts_as_signed_in() {
        assert!(has_subscription(
            br#"{"loggedIn":true,"authMethod":"claude.ai"}"#
        ));
        assert!(!has_subscription(
            br#"{"loggedIn":true,"authMethod":"api_key"}"#
        ));
        assert!(!has_subscription(
            br#"{"loggedIn":false,"authMethod":"none"}"#
        ));
        assert!(!has_subscription(b"claude: unknown command"));
    }

    /// Asks the real Claude Code of this computer, on its plan.
    #[tokio::test]
    #[ignore = "needs a signed-in Claude Code and uses a little of its plan"]
    async fn a_real_answer() {
        let c = ClaudeCode::new("haiku".into(), "low".into(), Duration::from_secs(90));
        c.check_credentials().await.unwrap();
        c.warm().await;
        for _ in 0..3 {
            let t = std::time::Instant::now();
            let lines = Mutex::new(Vec::new());
            let r = c
                .plan_streaming(
                    &PlanRequest {
                        system: SYSTEM.into(),
                        user: "Task: open Notepad\n\nStep 1 of at most 5. No screenshot this step: act by element id.\n\nNothing has been done yet.\n\nReply with the next action lines.".into(),
                        ..PlanRequest::default()
                    },
                    &|l| lines.lock().unwrap().push(l.to_string()),
                )
                .await
                .unwrap();
            println!(
                "{:?} {:?} {:?}",
                t.elapsed(),
                lines.lock().unwrap(),
                r.usage
            );
            assert!(r.text.contains("open \"Notepad\""), "{}", r.text);
            assert_eq!(r.text, lines.into_inner().unwrap().join("\n"));
        }
    }
}
