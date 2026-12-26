use wiremock::matchers::{body_partial_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::*;

fn at(url: &str) -> OpenAiCompat {
    OpenAiCompat::new(OpenAiCompatConfig {
        name: "Test".into(),
        base_url: url.into(),
        api_key: Some("test-key".into()),
        model: "test-model".into(),
        effort: "low".into(),
        timeout: Duration::from_secs(5),
    })
    .unwrap()
}

fn provider(server: &MockServer) -> OpenAiCompat {
    at(&format!("{}/v1/", server.uri()))
}

fn done() -> ResponseTemplate {
    ResponseTemplate::new(200)
        .set_body_json(json!({ "choices": [{ "message": { "content": "done" } }] }))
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
    let content = &body["messages"][1]["content"];
    let url = content[0]["image_url"]["url"].as_str().unwrap();
    assert!(url.starts_with("data:image/jpeg;base64,/9j/"));
    assert_eq!(content[1]["text"], "task");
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
    let Error::Service(e) = err else {
        panic!("{err}")
    };
    assert_eq!(e.trouble, Trouble::Key);
    assert!(e.text.starts_with("Test did not accept the API key"));
    assert_eq!(e.detail, "HTTP 401: bad key");
}

#[tokio::test]
async fn streams_sse_lines_and_usage() {
    let server = MockServer::start().await;
    let sse = concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"wp \\\"Open\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"\\\"\\nkey win+r\\n\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"done\"}}]}\n\n",
        "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":400,\"completion_tokens\":8,\"prompt_tokens_details\":{\"cached_tokens\":100}}}\n\n",
        "data: [DONE]\n\n"
    );
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(sse, "text/event-stream"))
        .mount(&server)
        .await;
    let seen = std::sync::Mutex::new(Vec::new());
    let on_line = |l: &str| seen.lock().unwrap().push(l.to_string());
    let reply = provider(&server)
        .plan_streaming(&PlanRequest::default(), &on_line)
        .await
        .unwrap();
    assert_eq!(
        *seen.lock().unwrap(),
        vec!["wp \"Open\"", "key win+r", "done"]
    );
    assert_eq!(reply.text, "wp \"Open\"\nkey win+r\ndone");
    assert_eq!(reply.usage.input_tokens, 400);
    assert_eq!(reply.usage.cached_input_tokens, 100);
    assert_eq!(reply.usage.output_tokens, 8);
}

/// OpenRouter answers 200 and puts the upstream failure into the stream.
#[tokio::test]
async fn an_error_inside_a_stream_is_an_error() {
    let server = MockServer::start().await;
    let sse = concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"\"}}]}\n\n",
        "data: {\"error\":{\"code\":502,\"message\":\"upstream failed\"},\"choices\":[]}\n\n",
    );
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(sse, "text/event-stream"))
        .mount(&server)
        .await;
    let e = provider(&server)
        .plan_streaming(&PlanRequest::default(), &|_: &str| {})
        .await
        .unwrap_err();
    assert_eq!(e.trouble(), Some(Trouble::Busy));
}

/// A server that refuses `max_tokens`, then `temperature`, then thinking is asked again without
/// them, and the next request starts from what was learned.
#[tokio::test]
async fn drops_the_fields_a_server_does_not_take() {
    let server = MockServer::start().await;
    for (n, (field, value, words)) in [
        (
            "max_tokens",
            json!(4096),
            "Unsupported parameter: 'max_tokens'. Use 'max_completion_tokens' instead.",
        ),
        (
            "temperature",
            json!(0),
            "'temperature' does not support 0 with this model",
        ),
        (
            "reasoning_effort",
            json!("none"),
            "\"test-model\" does not support thinking",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        Mock::given(method("POST"))
            .and(body_partial_json(json!({ field: value })))
            .respond_with(
                ResponseTemplate::new(400).set_body_json(json!({ "error": { "message": words } })),
            )
            .with_priority(n as u8 + 1)
            .expect(1)
            .mount(&server)
            .await;
    }
    Mock::given(method("POST"))
        .respond_with(done())
        .with_priority(9)
        .expect(2)
        .mount(&server)
        .await;
    let p = provider(&server);
    let req = PlanRequest {
        max_tokens: 200,
        ..PlanRequest::default()
    };
    assert_eq!(p.plan(&req).await.unwrap().text, "done");
    assert_eq!(p.plan(&req).await.unwrap().text, "done");
    let last = server.received_requests().await.unwrap().pop().unwrap();
    let body: Value = serde_json::from_slice(&last.body).unwrap();
    assert_eq!(body["max_completion_tokens"], 200);
    assert!(body.get("temperature").is_none() && body.get("reasoning_effort").is_none());
}

#[test]
fn requests_fit_the_service() {
    let req = PlanRequest {
        image_jpeg: Some(vec![1]),
        max_tokens: 1024,
        ..PlanRequest::default()
    };
    let body = |url: &str| {
        let p = at(url);
        p.body(&req, true, p.shape())
    };
    let openai = body("https://api.openai.com/v1");
    assert_eq!(openai["max_completion_tokens"], 4096);
    assert_eq!(openai["reasoning_effort"], "low");
    assert_eq!(
        openai["messages"][1]["content"][0]["image_url"]["detail"],
        "original"
    );
    assert!(openai.get("temperature").is_none() && openai.get("max_tokens").is_none());
    let router = body("https://openrouter.ai/api/v1");
    assert_eq!(router["reasoning"]["effort"], "low");
    assert_eq!(router["max_tokens"], 4096);
    let local = body("http://localhost:11434/v1");
    assert_eq!(local["reasoning_effort"], "none");
    assert_eq!(local["temperature"], 0);
}

#[test]
fn what_error_statuses_mean() {
    let cloud = at("https://api.example.com/v1");
    let t = |s: u16, b: &str| cloud.refusal(s, b).trouble;
    assert_eq!(t(401, ""), Trouble::Key);
    assert_eq!(
        t(
            400,
            r#"[{"error":{"message":"API key not valid. Please pass a valid API key."}}]"#
        ),
        Trouble::Key
    );
    assert_eq!(t(402, ""), Trouble::Credit);
    assert_eq!(
        t(429, r#"{"error":{"code":"insufficient_quota"}}"#),
        Trouble::Credit
    );
    assert_eq!(t(429, "slow down"), Trouble::RateLimit);
    assert_eq!(t(503, ""), Trouble::Busy);
    assert_eq!(t(404, ""), Trouble::Model);
    let e = cloud.refusal(400, r#"{"error":{"message":"context too long"}}"#);
    assert_eq!(e.trouble, Trouble::Rejected);
    assert_eq!(e.text, "Test did not accept the request: context too long");
    let local = at("http://localhost:11434/v1");
    let e = local.refusal(404, r#"{"error":{"message":"model not found"}}"#);
    assert!(e.text.contains("ollama pull test-model"), "{}", e.text);
    let e = local.refusal(
        400,
        r#"{"error":"this model does not support image input"}"#,
    );
    assert!(e.text.contains("cannot see pictures"), "{}", e.text);
    // Strata and PolyStrata.
    let strata = at("http://127.0.0.1:8080/v1");
    let e = strata.refusal(
        404,
        r#"{"error":{"message":"The model 'test-model' is not loaded; currently serving 'qwen3.8-flash-next-iq3_s'","code":"model_not_found"}}"#,
    );
    assert_eq!(e.trouble, Trouble::Model);
    assert!(!e.text.contains("ollama"), "{}", e.text);
    assert!(
        e.text
            .contains("currently serving 'qwen3.8-flash-next-iq3_s'"),
        "{}",
        e.text
    );
    for said in [
        "this server was started without the vision encoder (run setup again)",
        "this engine was started without --vision",
    ] {
        let e = strata.refusal(400, &json!({ "error": { "message": said } }).to_string());
        assert!(e.text.contains("cannot see pictures"), "{}", e.text);
    }
}

#[tokio::test]
async fn a_server_that_is_off_is_named() {
    let e = at("http://127.0.0.1:9/v1")
        .plan(&PlanRequest::default())
        .await
        .unwrap_err();
    assert!(e.is_transient());
    assert!(
        e.to_string()
            .starts_with("Nothing answers at http://127.0.0.1:9/v1"),
        "{e}"
    );
}

#[tokio::test]
async fn lists_models() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": [
                { "id": "models/b" },
                { "id": "a" },
                { "x": 1 }
            ]
        })))
        .mount(&server)
        .await;
    let served = provider(&server).list_models().await.unwrap();
    let ids: Vec<&str> = served.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, ["a", "b"]);
    assert_eq!(served[0].sees, None);
}

#[tokio::test]
async fn freellmapi_queries_ready_vision_models() {
    use wiremock::matchers::query_param;
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/freellmapi/v1/models"))
        .and(query_param("supports_vision", "true"))
        .and(query_param("execution_status", "ready"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": [
                { "id": "auto", "supports_vision": true, "execution_status": "ready" },
                { "id": "embed-auto", "type": "embedding" },
                { "id": "text-embedding-3-small" },
                { "id": "whisper-large-v3" },
                { "id": "gpt-4o-mini-tts" },
                { "id": "dall-e-3" },
                { "id": "text-only", "supports_vision": false },
                { "id": "down-model", "supports_vision": true, "execution_status": "exhausted" },
                { "id": "vision-ok", "supports_vision": true, "execution_status": "ready" },
                { "id": "no-img", "architecture": { "input_modalities": ["text"], "output_modalities": ["text"] } },
                { "id": "img-ok", "architecture": { "input_modalities": ["text", "image"], "output_modalities": ["text"] } }
            ]
        })))
        .mount(&server)
        .await;
    let p = OpenAiCompat::new(OpenAiCompatConfig {
        name: "FreeLLMAPI".into(),
        base_url: format!("{}/freellmapi/v1", server.uri()),
        api_key: Some("freellmapi-test".into()),
        model: "auto".into(),
        effort: "low".into(),
        timeout: Duration::from_secs(5),
    })
    .unwrap();
    let served = p.list_models().await.unwrap();
    let ids: Vec<&str> = served.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, ["auto", "img-ok", "vision-ok"]);
}

/// What Strata lists: the model it runs, its other names, and one that makes pictures.
fn strata_list() -> Value {
    let reads =
        |kinds: &[&str]| json!({ "input_modalities": kinds, "output_modalities": ["text"] });
    json!({ "object": "list", "data": [
        { "id": "nemochonk-ultra", "owned_by": "strata", "architecture": reads(&["text", "image"]) },
        { "id": "my-model", "alias_of": "nemochonk-ultra", "architecture": reads(&["text", "image"]) },
        { "id": "qwen-image", "architecture":
            { "input_modalities": ["text"], "output_modalities": ["image"] } },
    ] })
}

#[tokio::test]
async fn the_model_a_server_runs_is_the_one_that_counts() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(200).set_body_json(strata_list()))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(body_partial_json(json!({ "model": "nemochonk-ultra" })))
        .respond_with(done())
        .expect(1)
        .mount(&server)
        .await;
    let p = provider(&server);
    let served = p.list_models().await.unwrap();
    let ids: Vec<&str> = served.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, ["my-model", "nemochonk-ultra"]);
    assert!(served.iter().all(|m| m.sees == Some(true)));

    assert_eq!(p.model(), "test-model");
    p.settle().await;
    assert_eq!(p.model(), "nemochonk-ultra");
    p.plan(&PlanRequest::default()).await.unwrap();
}

#[test]
fn only_a_server_with_one_model_answers_for_every_name() {
    let m = |id: &str, alias_of: Option<&str>| Served {
        id: id.into(),
        sees: None,
        alias_of: alias_of.map(Into::into),
    };
    let one = [m("real", None), m("nick", Some("real"))];
    for asked in ["real", "nick", "something else"] {
        assert_eq!(answering(&one, asked), "real");
    }
    let two = [m("a", None), m("b", None)];
    assert_eq!(answering(&two, "b"), "b");
    assert_eq!(answering(&two, "c"), "c");
    assert_eq!(answering(&[], "c"), "c");
}

/// The key and the screenshot must not follow a redirect to another host.
#[tokio::test]
async fn does_not_follow_redirects() {
    let other = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(done())
        .expect(0)
        .mount(&other)
        .await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(307)
                .insert_header("location", format!("{}/v1/chat/completions", other.uri())),
        )
        .mount(&server)
        .await;
    assert!(
        provider(&server)
            .plan(&PlanRequest::default())
            .await
            .is_err()
    );
}

#[test]
fn content_parts_are_joined() {
    let v = json!({ "choices": [{ "message": { "content": [
        { "type": "text", "text": "key " }, { "type": "text", "text": "enter" }
    ] } }] });
    assert_eq!(reply_text(&v).as_deref(), Some("key enter"));
}

#[tokio::test]
async fn a_slow_answer_is_not_a_missing_server() {
    let server = MockServer::start().await;
    let late = Duration::from_secs(3);
    Mock::given(method("POST"))
        .respond_with(done().set_delay(late))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_delay(late))
        .mount(&server)
        .await;
    let mut p = OpenAiCompat::new(OpenAiCompatConfig {
        timeout: Duration::from_millis(200),
        ..provider(&server).cfg
    })
    .unwrap();
    let req = PlanRequest {
        system: "sys".into(),
        user: "task".into(),
        image_jpeg: None,
        max_tokens: 200,
    };

    let e = p.plan(&req).await.unwrap_err();
    assert_eq!(e.trouble(), Some(Trouble::Unreachable));
    assert!(e.to_string().contains("Try a smaller model"), "{e}");
    assert!(e.to_string().contains("more time"), "{e}");
    let e = p.list_models_within(Duration::from_millis(200)).await;
    let e = e.unwrap_err().to_string();
    assert!(e.contains("which models it has"), "{e}");

    p.local = false;
    let e = p.plan(&req).await.unwrap_err().to_string();
    assert!(e.starts_with("Test took too long to answer"), "{e}");
}
