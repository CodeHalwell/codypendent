use super::*;
use agent_framework_core::types::FunctionResultContent;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;

const STREAM: &str = concat!(
    "{\"model\":\"reported-qwen\",\"message\":{\"role\":\"assistant\",\"thinking\":\"Check π and 雪.\"},\"done\":false}\n",
    "{\"model\":\"reported-qwen\",\"message\":{\"role\":\"assistant\",\"content\":\"Corrected.\"},\"done\":false}\n",
    "{\"model\":\"reported-qwen\",\"message\":{\"role\":\"assistant\",\"content\":\"\"},\"done\":true,\"done_reason\":\"stop\",\"prompt_eval_count\":173,\"eval_count\":29}\n",
);

fn history() -> Vec<Message> {
    vec![
        Message::system("Use the fixture worktree."),
        Message::user("Read the source."),
        Message::with_contents(
            Role::assistant(),
            vec![
                Content::TextReasoning(TextReasoningContent {
                    text: "Inspect first.".into(),
                    ..Default::default()
                }),
                Content::FunctionCall(FunctionCallContent::new(
                    "original-call",
                    "read_source",
                    Some(FunctionArguments::Raw("{\"path\":\"words.py\"}".into())),
                )),
            ],
        ),
        Message::with_contents(
            Role::tool(),
            vec![Content::FunctionResult(FunctionResultContent::new(
                "original-call",
                Some(json!("source text")),
            ))],
        ),
        Message::user("Continue the correction."),
    ]
}

fn assembled(updates: Vec<ChatResponseUpdate>) -> ChatResponse {
    let mut response = ChatResponse::default();
    for update in updates {
        response.absorb_update(update);
    }
    response.finalize();
    response
}

fn answer(response: &ChatResponse) -> String {
    response
        .messages
        .iter()
        .flat_map(|message| &message.contents)
        .filter_map(|content| match content {
            Content::Text(value) => Some(value.text.as_str()),
            _ => None,
        })
        .collect()
}

fn structured_body(model: &str) -> Value {
    json!({
        "model":model,
        "messages":native_messages(&history(), None).unwrap(),
        "tools":[{"type":"function","function":{"name":"read_source","parameters":{"type":"object","properties":{"path":{"type":"string"}},"required":["path"]}}}]
    })
}

#[test]
fn structured_qwen_turn_keeps_evidence_role_and_honours_explicit_settings() {
    for model in ["qwen3.5:2b", "library/qwen3.5:2b-q4_K_M"] {
        let mut body = structured_body(model);
        body["think"] = json!(true);
        assert!(StructuredTurn::configure(&mut body).is_some());
        assert!(body.get("tools").is_none());
        assert!(body["format"]["oneOf"].is_array());
        assert_eq!(body["think"], true);
        let history = body["messages"].as_array().unwrap();
        assert!(history[1]["content"]
            .as_str()
            .unwrap()
            .contains("read_source"));
        assert_eq!(history[1]["role"], "user");
        assert!(!history[0]["content"]
            .as_str()
            .unwrap()
            .contains("read_source"));
        assert!(history[3].get("tool_calls").is_none());
        assert_eq!(
            serde_json::from_str::<Value>(history[3]["content"].as_str().unwrap()).unwrap(),
            json!({"tool":"read_source","arguments":{"path":"words.py"}})
        );
        assert_eq!(history[4]["role"], "tool");
        assert_eq!(history[4]["tool_name"], "read_source");
        assert!(history[4]["content"]
            .as_str()
            .unwrap()
            .contains("source text"));
    }
    for model in ["qwen3.5:27b", "other:2b", "qwen3.5:2b:cloud"] {
        let mut body = structured_body(model);
        let before = body.clone();
        assert!(StructuredTurn::configure(&mut body).is_none());
        assert_eq!(body, before);
    }
    let mut custom_format = structured_body("qwen3.5:2b");
    custom_format["format"] = json!("json");
    assert!(StructuredTurn::configure(&mut custom_format).is_none());
}

#[test]
fn structured_qwen_yields_only_complete_advertised_proposals_and_real_usage() {
    let decoder = || {
        let mut d = Decoder::new(vec![]);
        d.structured = StructuredTurn::configure(&mut structured_body("qwen3.5:2b"));
        d
    };
    let mut d = decoder();
    let frame = |text: &str, done: bool| json!({"model":"reported-model","message":{"content":text},"done":done,"eval_count":9,"prompt_eval_count":152});
    assert!(d
        .normalize(frame("{\"tool\":\"read_source\",", false))
        .unwrap()
        .contents
        .is_empty());
    let done = d
        .normalize(frame("\"arguments\":{\"path\":\"pkg/widget.py\"}}", true))
        .unwrap();
    assert_eq!(done.model.as_deref(), Some("reported-model"));
    assert_eq!(done.finish_reason, Some(FinishReason::tool_calls()));
    let response = assembled(vec![done]);
    assert!(answer(&response).is_empty());
    let call = response.messages[0]
        .contents
        .iter()
        .find_map(Content::as_function_call)
        .unwrap();
    assert_eq!(call.name, "read_source");
    assert_eq!(call.parse_arguments().unwrap()["path"], "pkg/widget.py");
    assert_eq!(response.usage_details.unwrap().total_token_count, Some(161));
    let finish = decoder()
        .normalize(frame(
            "{\"answer\":\"A literal <tool_call> is text.\"}",
            true,
        ))
        .unwrap();
    assert_eq!(
        answer(&assembled(vec![finish])),
        "A literal <tool_call> is text."
    );
    for invalid in [
        "{",
        "{}",
        "{\"tool\":\"other\",\"arguments\":{}}",
        "{\"tool\":\"read_source\",\"arguments\":\"{}\"}",
        "{\"tool\":\"read_source\",\"arguments\":{},\"answer\":\"done\"}",
        "{\"answer\":\" \"}",
    ] {
        assert!(
            decoder().normalize(frame(invalid, true)).is_err(),
            "{invalid}"
        );
    }
    let mut oversized = decoder();
    oversized
        .normalize(frame(&"x".repeat(LINE_BYTES), false))
        .unwrap();
    assert!(oversized.normalize(frame("x", true)).is_err());
}

#[test]
fn native_route_requires_explicit_local_ollama_and_preserves_cloud_routes() {
    for endpoint in [
        "http://127.0.0.1:11434/v1",
        "http://localhost:12345",
        "http://[::1]:11434/v1",
    ] {
        assert!(is_local_ollama(Some("ollama"), endpoint, "qwen3.5:2b"));
        assert!(!is_local_ollama(None, endpoint, "qwen3.5:2b"));
        assert!(!is_local_ollama(Some("openai"), endpoint, "qwen3.5:2b"));
        assert!(!is_local_ollama(
            Some("ollama"),
            endpoint,
            "deepseek-v4.1-flash:cloud"
        ));
    }
    for endpoint in [
        "https://ollama.com/v1",
        "http://192.0.2.1:11434/v1",
        "ftp://localhost/v1",
        "http://user:password@localhost/v1",
    ] {
        assert!(!is_local_ollama(Some("ollama"), endpoint, "qwen3.5:2b"));
    }
}

#[test]
fn native_request_honors_configured_context_and_replays_tool_identity_and_reasoning() {
    let mut options = ChatOptions::new();
    options
        .additional_properties
        .insert("options".into(), json!({"num_batch":32,"num_ctx":4096}));
    // The OpenAI-style cap must reach Ollama as `num_predict` — an unmapped
    // `max_tokens` would be ignored by `/api/chat` and generate unbounded.
    options.max_tokens = Some(256);
    let body = request_body("qwen3.5:2b", Some(32768), &history(), &options).unwrap();
    assert_eq!(
        body["options"],
        json!({"num_ctx":32768,"num_batch":32,"num_predict":256})
    );
    assert_eq!(body["messages"][2]["thinking"], "Inspect first.");
    assert_eq!(
        body["messages"][2]["tool_calls"][0],
        json!({"id":"original-call","function":{"name":"read_source","arguments":{"path":"words.py"}}})
    );
    assert_eq!(body["messages"][3]["tool_call_id"], "original-call");
    assert_eq!(body["messages"][3]["tool_name"], "read_source");
    assert_eq!(body["messages"][3]["content"], "source text");
    let unknown = request_body("qwen", None, &[], &ChatOptions::new()).unwrap();
    assert!(unknown["options"].get("num_ctx").is_none());
}

#[test]
fn invalid_tool_history_and_unrepresentable_options_fail_explicitly() {
    let mut messages = history();
    messages.remove(2);
    assert!(request_body("qwen", Some(32768), &messages, &ChatOptions::new()).is_err());
    let mut options = ChatOptions::new();
    options.tool_choice = Some(ToolMode::required_any());
    assert!(request_body("qwen", Some(32768), &[], &options).is_err());
    options.tool_choice = None;
    options
        .additional_properties
        .insert("unsupported".into(), json!(true));
    assert!(request_body("qwen", Some(32768), &[], &options).is_err());
}

#[test]
fn every_byte_fragment_preserves_unicode_reasoning_usage_and_reported_model() {
    for split in 0..=STREAM.len() {
        let mut decoder = Decoder::new(Vec::new());
        let mut updates = decoder.push(&STREAM.as_bytes()[..split], false).unwrap();
        updates.extend(decoder.push(&STREAM.as_bytes()[split..], true).unwrap());
        let response = assembled(updates);
        assert_eq!(response.model.as_deref(), Some("reported-qwen"));
        assert_eq!(answer(&response), "Corrected.");
        assert!(response.messages[0].contents.iter().any(|content| matches!(content, Content::TextReasoning(value) if value.text == "Check π and 雪.")));
        let usage = response.usage_details.unwrap();
        assert_eq!(usage.input_token_count, Some(173));
        assert_eq!(usage.output_token_count, Some(29));
        assert_eq!(usage.total_token_count, Some(202));
    }
}

#[test]
fn tool_only_stream_retains_reported_identity_and_keeps_distinct_idless_calls() {
    let record = json!({"model":"reported-qwen","message":{"tool_calls":[
        {"function":{"index":0,"name":"read_source","arguments":{"path":"words.py"}}},
        {"function":{"index":0,"name":"read_source","arguments":{"path":"cli.py"}}}
    ]},"done":false});
    let mut decoder = Decoder::new(Vec::new());
    let first = decoder.normalize(record).unwrap();
    let second = decoder
        .normalize(json!({"message":{"content":""},"done":true,"eval_count":0}))
        .unwrap();
    assert_eq!(first.model.as_deref(), Some("reported-qwen"));
    assert_eq!(second.model.as_deref(), Some("reported-qwen"));
    let response = assembled(vec![first, second]);
    let calls: Vec<_> = response.messages[0]
        .contents
        .iter()
        .filter_map(Content::as_function_call)
        .collect();
    assert_eq!(calls.len(), 2);
    assert_ne!(calls[0].call_id, calls[1].call_id);
    assert_eq!(calls[0].parse_arguments().unwrap()["path"], "words.py");
    assert_eq!(calls[1].parse_arguments().unwrap()["path"], "cli.py");
    let usage = response.usage_details.unwrap();
    assert_eq!(usage.output_token_count, Some(0));
    assert_eq!(usage.input_token_count, None);
    assert_eq!(usage.total_token_count, None);
}

#[test]
fn missing_model_and_usage_stay_unknown_and_each_response_starts_fresh() {
    let mut decoder = Decoder::new(Vec::new());
    let response = assembled(vec![decoder
        .normalize(json!({"message":{"content":"Unreported."},"done":true}))
        .unwrap()]);
    assert_eq!(response.model, None);
    assert_eq!(response.usage_details, None);
    let mut first = Decoder::new(Vec::new());
    first
        .normalize(json!({"model":"previous","done":true}))
        .unwrap();
    let mut next = Decoder::new(Vec::new());
    assert_eq!(next.normalize(json!({"done":true})).unwrap().model, None);
}

#[test]
fn malformed_truncated_oversized_and_provider_error_streams_fail_closed() {
    assert!(Decoder::new(Vec::new()).push(b"{bad}\n", true).is_err());
    assert!(Decoder::new(Vec::new())
        .push(b"{\"message\":{\"content\":\"partial\"}}\n", true)
        .is_err());
    assert!(Decoder::new(Vec::new())
        .push(&vec![b'x'; LINE_BYTES + 1], false)
        .is_err());
    let mut total = Decoder::new(Vec::new());
    total.total = RESPONSE_BYTES;
    assert!(total.push(b"x", false).is_err());
    let error = Decoder::new(vec!["fixture-secret".into()])
        .push(b"{\"error\":\"refused fixture-secret\"}\n", true)
        .unwrap_err();
    assert!(!error.to_string().contains("fixture-secret"));
    assert!(error.to_string().contains("redacted"));
}

struct FakeServer {
    endpoint: String,
    request: oneshot::Receiver<Value>,
    disconnected: oneshot::Receiver<()>,
    task: tokio::task::JoinHandle<()>,
}

async fn read_request(peer: &mut TcpStream) -> Value {
    let mut headers = Vec::new();
    while !headers.ends_with(b"\r\n\r\n") {
        let mut byte = [0];
        peer.read_exact(&mut byte).await.unwrap();
        headers.push(byte[0]);
        assert!(headers.len() < 8192);
    }
    let headers = String::from_utf8(headers).unwrap();
    let length = headers
        .lines()
        .find_map(|line| {
            line.to_ascii_lowercase()
                .strip_prefix("content-length:")
                .map(|value| value.trim().parse::<usize>().unwrap())
        })
        .unwrap();
    assert!(length < 65536);
    let mut body = vec![0; length];
    peer.read_exact(&mut body).await.unwrap();
    json!({"path":headers.lines().next().unwrap(),"body":serde_json::from_slice::<Value>(&body).unwrap()})
}

async fn fake_server(chunks: Vec<Vec<u8>>, hold: bool) -> FakeServer {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
    let (sent, request) = oneshot::channel();
    let (closed, disconnected) = oneshot::channel();
    let task = tokio::spawn(async move {
        let (mut peer, _) = listener.accept().await.unwrap();
        let value = read_request(&mut peer).await;
        let _ = sent.send(value);
        peer.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n").await.unwrap();
        for chunk in chunks {
            peer.write_all(format!("{:x}\r\n", chunk.len()).as_bytes())
                .await
                .unwrap();
            peer.write_all(&chunk).await.unwrap();
            peer.write_all(b"\r\n").await.unwrap();
        }
        if hold {
            let mut byte = [0];
            assert_eq!(
                tokio::time::timeout(Duration::from_secs(2), peer.read(&mut byte))
                    .await
                    .unwrap()
                    .unwrap(),
                0
            );
        } else {
            peer.write_all(b"0\r\n\r\n").await.unwrap();
        }
        let _ = closed.send(());
    });
    FakeServer {
        endpoint,
        request,
        disconnected,
        task,
    }
}

#[tokio::test]
async fn real_http_uses_native_path_and_context_with_actual_framework_response() {
    let server = fake_server(
        STREAM.as_bytes().chunks(7).map(<[u8]>::to_vec).collect(),
        false,
    )
    .await;
    let client = OllamaChatClient::new(
        &server.endpoint,
        "configured-qwen",
        Some(32768),
        HeaderMap::new(),
        Vec::new(),
    )
    .unwrap();
    let response = client
        .get_response(history(), ChatOptions::new())
        .await
        .unwrap();
    let request = server.request.await.unwrap();
    assert_eq!(request["path"], "POST /api/chat HTTP/1.1");
    assert_eq!(request["body"]["options"]["num_ctx"], 32768);
    assert_eq!(request["body"]["model"], "configured-qwen");
    assert_eq!(response.model.as_deref(), Some("reported-qwen"));
    assert_eq!(answer(&response), "Corrected.");
    assert_eq!(response.usage_details.unwrap().total_token_count, Some(202));
    server.task.await.unwrap();
}

#[tokio::test]
async fn dropping_the_stream_closes_owned_transport_without_a_background_reader() {
    let server = fake_server(
        vec![
            b"{\"model\":\"reported-qwen\",\"message\":{\"content\":\"partial\"},\"done\":false}\n"
                .to_vec(),
        ],
        true,
    )
    .await;
    let client = OllamaChatClient::new(
        &server.endpoint,
        "configured-qwen",
        Some(32768),
        HeaderMap::new(),
        Vec::new(),
    )
    .unwrap();
    let mut stream = client
        .get_streaming_response(Vec::new(), ChatOptions::new())
        .await
        .unwrap();
    assert_eq!(
        stream.next().await.unwrap().unwrap().text_content(),
        "partial"
    );
    drop(stream);
    tokio::time::timeout(Duration::from_secs(2), server.disconnected)
        .await
        .unwrap()
        .unwrap();
    server.task.await.unwrap();
}

async fn waiting_for_headers_server() -> FakeServer {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
    let (sent, request) = oneshot::channel();
    let (closed, disconnected) = oneshot::channel();
    let task = tokio::spawn(async move {
        let (mut peer, _) = listener.accept().await.unwrap();
        let _ = sent.send(read_request(&mut peer).await);
        let mut byte = [0];
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(2), peer.read(&mut byte))
                .await
                .unwrap()
                .unwrap(),
            0
        );
        let _ = closed.send(());
    });
    FakeServer {
        endpoint,
        request,
        disconnected,
        task,
    }
}

#[tokio::test]
async fn request_timeout_diagnostic_is_explicit_and_does_not_leak_credentials() {
    let server = waiting_for_headers_server().await;
    let mut headers = HeaderMap::new();
    let mut authorization =
        reqwest::header::HeaderValue::from_static("Bearer fixture-header-secret");
    authorization.set_sensitive(true);
    headers.insert(reqwest::header::AUTHORIZATION, authorization);
    let mut client = OllamaChatClient::new(
        &server.endpoint,
        "configured-qwen",
        Some(32768),
        headers,
        vec![("token".into(), "fixture-query-secret".into())],
    )
    .unwrap();
    client.http = reqwest::Client::builder()
        .no_proxy()
        .read_timeout(Duration::from_millis(25))
        .build()
        .unwrap();
    let error = client
        .post(&json!({"model":"fixture","messages":[]}))
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("timed out"), "{error}");
    for secret in [
        &server.endpoint,
        "fixture-header-secret",
        "fixture-query-secret",
        "token=",
    ] {
        assert!(
            !error.contains(secret),
            "transport diagnostic leaked a URL or credential"
        );
    }
    server.disconnected.await.unwrap();
    server.task.await.unwrap();
}

#[tokio::test]
async fn connection_failure_is_identified_without_exposing_the_endpoint() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
    drop(listener);
    let client = OllamaChatClient::new(
        &endpoint,
        "configured-qwen",
        Some(32768),
        HeaderMap::new(),
        Vec::new(),
    )
    .unwrap();
    let error = client
        .post(&json!({"model":"fixture","messages":[]}))
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("connection error"), "{error}");
    assert!(!error.contains(&endpoint));
    assert!(!error.contains("127.0.0.1"));
}

#[tokio::test]
async fn cancelling_prefill_before_headers_closes_the_owned_connection() {
    let server = waiting_for_headers_server().await;
    let client = OllamaChatClient::new(
        &server.endpoint,
        "configured-qwen",
        Some(32768),
        HeaderMap::new(),
        Vec::new(),
    )
    .unwrap();
    let request =
        tokio::spawn(async move { client.post(&json!({"model":"fixture","messages":[]})).await });
    server.request.await.unwrap();
    request.abort();
    assert!(request.await.unwrap_err().is_cancelled());
    tokio::time::timeout(Duration::from_secs(2), server.disconnected)
        .await
        .unwrap()
        .unwrap();
    server.task.await.unwrap();
}
