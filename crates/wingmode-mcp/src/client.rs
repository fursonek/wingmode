//! The tools of other MCP servers, for Wingmode's flights.
//!
//! A [`Toolbox`] keeps the servers running on a runtime of its own, so it outlives a flight:
//! starting one with `npx` takes seconds, and the next flight should not wait again.

use std::collections::HashMap;
use std::fmt;
use std::pin::Pin;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use http::{HeaderName, HeaderValue};
use rmcp::model::{
    CallToolRequestParams, CallToolResult, ClientCapabilities, ClientConfig, ContentBlock,
    Implementation, JsonObject, ProtocolVersion, ResourceContents,
};
use rmcp::service::{ClientLifecycleMode, ClientServiceExt, RoleClient, RunningService};
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use rmcp::transport::{StreamableHttpClientTransport, TokioChildProcess, which_command};
use serde_json::Value;
use wingmode_config::{McpServer, McpServers};
use wingmode_core::{Error, Result, ToolInfo, Tools};
use wingmode_models::catalog::is_local;

/// `npx` may download the server first.
const START_LIMIT: Duration = Duration::from_secs(60);
const CALL_LIMIT: Duration = Duration::from_secs(120);

type Client = RunningService<RoleClient, ClientConfig>;

/// How a server is doing, for the settings page and `wingmode mcp list`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Off,
    Starting,
    Ready,
    Failed(String),
}

#[derive(Debug, Clone)]
pub struct Status {
    pub name: String,
    pub state: State,
    pub tools: Vec<ToolInfo>,
}

struct Server {
    settings: McpServer,
    state: State,
    /// Tells a start that finished late that its server was changed or removed meanwhile.
    generation: u64,
    client: Option<Client>,
    tools: Vec<ToolInfo>,
}

#[derive(Default)]
struct Shared {
    servers: Mutex<std::collections::BTreeMap<String, Server>>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, std::collections::BTreeMap<String, Server>> {
        // A panic elsewhere does not spoil the list.
        self.servers.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The servers the person added, and their tools.
pub struct Toolbox {
    shared: Arc<Shared>,
    rt: Option<tokio::runtime::Runtime>,
    on_change: Arc<dyn Fn() + Send + Sync>,
    generation: Mutex<u64>,
}

impl fmt::Debug for Toolbox {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.status()).finish()
    }
}

impl Drop for Toolbox {
    fn drop(&mut self) {
        // Dropping a client ends its server.
        self.shared.lock().clear();
        if let Some(rt) = self.rt.take() {
            rt.shutdown_background();
        }
    }
}

impl Toolbox {
    /// `on_change` is called from another thread whenever a server starts or fails.
    pub fn new(on_change: impl Fn() + Send + Sync + 'static) -> std::io::Result<Self> {
        Ok(Self {
            shared: Arc::default(),
            rt: Some(
                tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(1)
                    .thread_name("wingmode-tools")
                    .enable_all()
                    .build()?,
            ),
            on_change: Arc::new(on_change),
            generation: Mutex::new(0),
        })
    }

    /// Follows the settings: starts new and changed servers, ends removed ones, leaves the
    /// rest running. Returns at once.
    pub fn set(&self, wanted: &McpServers, local_only: bool) {
        let mut start = Vec::new();
        {
            let mut servers = self.shared.lock();
            servers.retain(|name, _| wanted.contains_key(name));
            for (name, w) in wanted {
                let refused = local_only && !w.url.is_empty() && !is_local(&w.url);
                if let Some(s) = servers.get_mut(name) {
                    let same = McpServer {
                        trusted: Vec::new(),
                        ..w.clone()
                    } == McpServer {
                        trusted: Vec::new(),
                        ..s.settings.clone()
                    };
                    let was_refused = matches!(&s.state, State::Failed(why) if why == LOCAL_ONLY);
                    if same && refused == was_refused {
                        s.settings.trusted.clone_from(&w.trusted);
                        for t in &mut s.tools {
                            t.trusted = is_trusted(&w.trusted, &t.name);
                        }
                        continue;
                    }
                }
                let state = if w.off {
                    State::Off
                } else if refused {
                    State::Failed(LOCAL_ONLY.into())
                } else {
                    State::Starting
                };
                let starting = state == State::Starting;
                let generation = self.next_generation();
                servers.insert(
                    name.clone(),
                    Server {
                        settings: w.clone(),
                        state,
                        generation,
                        client: None,
                        tools: Vec::new(),
                    },
                );
                if starting {
                    start.push((name.clone(), generation));
                }
            }
        }
        self.shared.changed.notify_all();
        for (name, generation) in start {
            self.start(name, generation);
        }
    }

    /// Starts a server that failed once more.
    pub fn restart(&self, name: &str) {
        let generation = self.next_generation();
        {
            let mut servers = self.shared.lock();
            let Some(s) = servers.get_mut(name).filter(|s| s.state != State::Off) else {
                return;
            };
            s.state = State::Starting;
            s.generation = generation;
            s.client = None;
            s.tools.clear();
        }
        self.start(name.into(), generation);
    }

    fn next_generation(&self) -> u64 {
        let mut g = self
            .generation
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *g += 1;
        *g
    }

    fn start(&self, name: String, generation: u64) {
        let Some(rt) = &self.rt else { return };
        let (shared, on_change) = (self.shared.clone(), self.on_change.clone());
        rt.spawn(async move {
            let settings = shared.lock().get(&name).map(|s| s.settings.clone());
            let Some(settings) = settings else { return };
            let made = match tokio::time::timeout(START_LIMIT, connect(&name, &settings)).await {
                Ok(r) => r,
                Err(_) => Err(format!(
                    "it did not answer within {} seconds",
                    START_LIMIT.as_secs()
                )),
            };
            {
                let mut servers = shared.lock();
                // Changed or removed meanwhile: this one is not wanted any more.
                let Some(s) = servers
                    .get_mut(&name)
                    .filter(|s| s.generation == generation)
                else {
                    return;
                };
                match made {
                    Ok((client, mut tools)) => {
                        for t in &mut tools {
                            t.trusted = is_trusted(&s.settings.trusted, &t.name);
                        }
                        tracing::info!(server = %name, tools = tools.len(), "MCP server ready");
                        s.client = Some(client);
                        s.tools = tools;
                        s.state = State::Ready;
                    }
                    Err(why) => {
                        tracing::warn!(server = %name, "MCP server failed: {why}");
                        s.state = State::Failed(why);
                    }
                }
            }
            shared.changed.notify_all();
            on_change();
        });
    }

    /// Waits until no server is starting any more, or `patience` runs out.
    pub fn settle(&self, patience: Duration) {
        let end = Instant::now() + patience;
        let mut servers = self.shared.lock();
        while servers.values().any(|s| s.state == State::Starting) {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            servers = self
                .shared
                .changed
                .wait_timeout(servers, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    pub fn status(&self) -> Vec<Status> {
        self.shared
            .lock()
            .iter()
            .map(|(name, s)| Status {
                name: name.clone(),
                state: s.state.clone(),
                tools: s.tools.clone(),
            })
            .collect()
    }
}

/// Why a server on the internet does not start with "Local only" on.
const LOCAL_ONLY: &str = "Local only is on, and this server is on the internet";

impl Tools for Toolbox {
    fn list(&self) -> Vec<ToolInfo> {
        self.shared
            .lock()
            .values()
            .flat_map(|s| s.tools.iter().cloned())
            .collect()
    }

    fn call<'a>(
        &'a self,
        name: &'a str,
        args: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<String>> + Send + 'a>> {
        Box::pin(async move {
            let (server, tool) = name
                .split_once('.')
                .ok_or_else(|| Error::Other(format!("there is no tool named {name}")))?;
            let args: JsonObject = serde_json::from_str(args)
                .map_err(|e| Error::Other(format!("the arguments are not a JSON object: {e}")))?;
            let peer = self
                .shared
                .lock()
                .get(server)
                .and_then(|s| s.client.as_ref())
                .map(|c| c.peer().clone())
                .ok_or_else(|| Error::Other(format!("{server} is not running")))?;
            if peer.is_transport_closed() {
                self.restart(server);
                return Err(Error::Other(format!(
                    "{server} had stopped and is starting again: try once more in a moment"
                )));
            }
            let rt = self
                .rt
                .as_ref()
                .ok_or_else(|| Error::Other("the tools have shut down".into()))?;
            let req = CallToolRequestParams::new(tool.to_string()).with_arguments(args);
            // The connection lives on our own runtime; the flight waits on its own. When the
            // person stops the flight, the guard ends the call too.
            let mut task =
                AbortOnDrop(rt.spawn(async move {
                    tokio::time::timeout(CALL_LIMIT, peer.call_tool(req)).await
                }));
            match (&mut task.0).await {
                Ok(Ok(Ok(r))) => read_result(r),
                Ok(Ok(Err(e))) => Err(Error::Other(e.to_string())),
                Ok(Err(_)) => Err(Error::Other(format!(
                    "it did not answer within {} seconds",
                    CALL_LIMIT.as_secs()
                ))),
                Err(e) => Err(Error::Other(e.to_string())),
            }
        })
    }
}

struct AbortOnDrop<T>(tokio::task::JoinHandle<T>);

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

fn is_trusted(trusted: &[String], full_name: &str) -> bool {
    let tool = full_name.split_once('.').map_or(full_name, |(_, t)| t);
    trusted.iter().any(|t| t == tool || t == "*")
}

/// Starts or reaches a server and asks what tools it has.
async fn connect(
    name: &str,
    s: &McpServer,
) -> std::result::Result<(Client, Vec<ToolInfo>), String> {
    let mut me = ClientConfig::default();
    me.capabilities = ClientCapabilities::default();
    me.client_info =
        Implementation::new("wingmode", env!("CARGO_PKG_VERSION")).with_title("Wingmode");
    // The newest protocol first; servers from before it get the older handshake.
    let mode = ClientLifecycleMode::Auto {
        preferred_versions: vec![ProtocolVersion::LATEST],
        legacy_version: None,
    };
    let client = if s.url.is_empty() {
        let transport = spawn(s)?;
        me.serve_with_lifecycle(transport, mode)
            .await
            .map_err(|e| e.to_string())?
    } else {
        let mut config = StreamableHttpClientTransportConfig::with_uri(s.url.as_str());
        config.custom_headers = headers(s)?;
        me.serve_with_lifecycle(StreamableHttpClientTransport::from_config(config), mode)
            .await
            .map_err(|e| e.to_string())?
    };
    let tools = client
        .peer()
        .list_all_tools()
        .await
        .map_err(|e| format!("it did not list its tools: {e}"))?
        .into_iter()
        .filter(|t| t.name.chars().all(name_char))
        .map(|t| ToolInfo {
            name: format!("{name}.{}", t.name),
            about: t
                .description
                .as_deref()
                .or(t.title.as_deref())
                .unwrap_or_default()
                .into(),
            args: signature(&t.input_schema),
            trusted: false,
        })
        .collect();
    Ok((client, tools))
}

/// What a `tool` line can spell.
fn name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/')
}

fn spawn(s: &McpServer) -> std::result::Result<TokioChildProcess, String> {
    // `npx` is `npx.cmd` on Windows.
    let mut cmd = which_command(&s.command)
        .map_err(|_| format!("there is no program named {}", s.command))?;
    cmd.args(&s.args).envs(&s.env);
    #[cfg(windows)]
    let cmd = {
        /// `CREATE_NO_WINDOW`: no console window pops up for the server.
        const NO_WINDOW: u32 = 0x0800_0000;
        let mut cmd = process_wrap::tokio::CommandWrap::from(cmd);
        cmd.wrap(process_wrap::tokio::CreationFlags(NO_WINDOW));
        cmd
    };
    let (child, _) = TokioChildProcess::builder(cmd)
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("{} did not start: {e}", s.command))?;
    Ok(child)
}

fn headers(s: &McpServer) -> std::result::Result<HashMap<HeaderName, HeaderValue>, String> {
    s.headers
        .iter()
        .map(|(k, v)| {
            let bad = |_| format!("the header {k} is not valid");
            let name = HeaderName::from_bytes(k.as_bytes()).map_err(|_| bad(()))?;
            let mut value = HeaderValue::from_str(v).map_err(|_| bad(()))?;
            value.set_sensitive(true);
            Ok((name, value))
        })
        .collect()
}

/// The text of a result. What is not text is named, so the model knows it was there.
fn read_result(r: CallToolResult) -> Result<String> {
    let mut parts: Vec<String> = Vec::new();
    for c in &r.content {
        match c {
            ContentBlock::Text(t) => parts.push(t.text.clone()),
            ContentBlock::Image(_) => parts.push("(a picture, not shown)".into()),
            ContentBlock::Audio(_) => parts.push("(a sound, not played)".into()),
            ContentBlock::Resource(e) => match &e.resource {
                ResourceContents::TextResourceContents { text, .. } => parts.push(text.clone()),
                _ => parts.push("(a file, not shown)".into()),
            },
            ContentBlock::ResourceLink(l) => parts.push(format!("(a link: {})", l.uri)),
            _ => {}
        }
    }
    if parts.iter().all(|p| p.trim().is_empty())
        && let Some(v) = &r.structured_content
    {
        parts.push(v.to_string());
    }
    let text = parts.join("\n");
    if r.is_error == Some(true) {
        return Err(Error::Other(if text.trim().is_empty() {
            "the tool failed without saying why".into()
        } else {
            text
        }));
    }
    Ok(text)
}

/// The longest description of one argument, and of all of them together.
const ARG_ABOUT: usize = 60;
const SIGNATURE: usize = 500;

/// A tool's JSON Schema as one short line: `{path: text (the file), limit?: number}`.
fn signature(schema: &JsonObject) -> String {
    let required: Vec<&str> = schema
        .get("required")
        .and_then(Value::as_array)
        .map(|r| r.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let Some(props) = schema.get("properties").and_then(Value::as_object) else {
        return "{}".into();
    };
    // What must be there comes first, in case the rest does not fit.
    let mut names: Vec<&String> = props.keys().collect();
    names.sort_by_key(|n| !required.contains(&n.as_str()));
    let mut out = String::from("{");
    for (i, name) in names.iter().enumerate() {
        let p = &props[name.as_str()];
        let mark = if required.contains(&name.as_str()) {
            ""
        } else {
            "?"
        };
        let about = p
            .get("description")
            .and_then(Value::as_str)
            .map(|d| {
                let d = d.split_whitespace().collect::<Vec<_>>().join(" ");
                let cut: String = d.chars().take(ARG_ABOUT).collect();
                format!(" ({cut}{})", if cut.len() < d.len() { "…" } else { "" })
            })
            .unwrap_or_default();
        let arg = format!("{name}{mark}: {}{about}", kind(p, 0));
        if out.len() + arg.len() > SIGNATURE {
            out.push_str(", …");
            break;
        }
        if i > 0 {
            out.push_str(", ");
        }
        out.push_str(&arg);
    }
    out.push('}');
    out
}

fn kind(p: &Value, depth: u8) -> String {
    if let Some(options) = p.get("enum").and_then(Value::as_array) {
        let words: Vec<String> = options.iter().take(12).map(Value::to_string).collect();
        return words.join("|");
    }
    let ty = match p.get("type") {
        Some(Value::String(t)) => t.as_str(),
        // `["string", "null"]`
        Some(Value::Array(ts)) => ts
            .iter()
            .filter_map(Value::as_str)
            .find(|t| *t != "null")
            .unwrap_or("any"),
        _ => "any",
    };
    match ty {
        "string" => "text".into(),
        "integer" | "number" => "number".into(),
        "boolean" => "true|false".into(),
        "array" => match p.get("items") {
            Some(i) if depth < 2 => format!("[{}]", kind(i, depth + 1)),
            _ => "[…]".into(),
        },
        "object" => match p.get("properties").and_then(Value::as_object) {
            Some(props) if depth < 2 => {
                let inner: Vec<String> = props
                    .iter()
                    .take(8)
                    .map(|(k, v)| format!("{k}: {}", kind(v, depth + 1)))
                    .collect();
                format!("{{{}}}", inner.join(", "))
            }
            _ => "{…}".into(),
        },
        _ => "any".into(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn object(v: Value) -> JsonObject {
        match v {
            Value::Object(o) => o,
            _ => panic!("not an object"),
        }
    }

    #[test]
    fn schemas_become_one_short_line() {
        let s = object(json!({
            "type": "object",
            "properties": {
                "limit": {"type": "integer"},
                "path": {"type": "string", "description": "The file\n to read"},
                "kind": {"enum": ["a", "b"]},
                "tags": {"type": "array", "items": {"type": "string"}},
                "at": {"type": ["object", "null"], "properties": {"line": {"type": "number"}}}
            },
            "required": ["path"]
        }));
        let line = signature(&s);
        assert!(
            line.starts_with("{path: text (The file to read), "),
            "{line}"
        );
        for part in [
            "limit?: number",
            r#"kind?: "a"|"b""#,
            "tags?: [text]",
            "at?: {line: number}",
        ] {
            assert!(line.contains(part), "{line}");
        }
        assert_eq!(signature(&JsonObject::new()), "{}");
        let long: serde_json::Map<String, Value> = (0..200)
            .map(|i| (format!("argument{i}"), json!({"type": "string"})))
            .collect();
        let line = signature(&object(json!({"properties": long})));
        assert!(
            line.len() < SIGNATURE + 10 && line.ends_with(", …}"),
            "{line}"
        );
    }

    #[test]
    fn results_are_read_as_text() {
        let ok = CallToolResult::success(vec![
            ContentBlock::text("one"),
            ContentBlock::image("AAAA", "image/png"),
        ]);
        assert_eq!(read_result(ok).unwrap(), "one\n(a picture, not shown)");
        let mut only_data = CallToolResult::success(vec![]);
        only_data.structured_content = Some(json!({"n": 1}));
        assert_eq!(read_result(only_data).unwrap(), r#"{"n":1}"#);
        let bad = CallToolResult::error(vec![ContentBlock::text("no such file")]);
        assert_eq!(read_result(bad).unwrap_err().to_string(), "no such file");
    }

    #[test]
    fn servers_that_cannot_start_say_why() {
        let b = Toolbox::new(|| {}).unwrap();
        let servers: McpServers = [
            (
                "gone".to_string(),
                McpServer {
                    command: "wingmode-no-such-program".into(),
                    ..McpServer::default()
                },
            ),
            (
                "asleep".to_string(),
                McpServer {
                    command: "wingmode-no-such-program".into(),
                    off: true,
                    ..McpServer::default()
                },
            ),
            (
                "far".to_string(),
                McpServer {
                    url: "https://example.com/mcp".into(),
                    ..McpServer::default()
                },
            ),
        ]
        .into();
        b.set(&servers, true);
        b.settle(Duration::from_secs(10));
        let s = b.status();
        assert_eq!(s[0].state, State::Off);
        assert_eq!(s[1].state, State::Failed(LOCAL_ONLY.into()));
        let State::Failed(why) = &s[2].state else {
            panic!("{s:?}")
        };
        assert!(why.contains("no program named"), "{why}");
        b.set(&McpServers::new(), true);
        assert!(b.status().is_empty());
    }
}
