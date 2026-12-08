use super::*;
use agent_framework_core::client::{ChatClient, ChatStream};
use agent_framework_core::types::{
    ChatOptions, ChatResponse, ChatResponseUpdate, Content, FunctionArguments, FunctionCallContent,
    Message, TextReasoningContent, UsageContent, UsageDetails,
};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Client {
    updates: Vec<ChatResponseUpdate>,
    requests: Arc<AtomicUsize>,
    fail: bool,
    hang: Option<Arc<tokio::sync::Notify>>,
}

#[async_trait]
impl ChatClient for Client {
    async fn get_response(
        &self,
        _: Vec<Message>,
        _: ChatOptions,
    ) -> agent_framework_core::error::Result<ChatResponse> {
        unreachable!()
    }
    async fn get_streaming_response(
        &self,
        _: Vec<Message>,
        _: ChatOptions,
    ) -> agent_framework_core::error::Result<ChatStream> {
        use futures::StreamExt;
        self.requests.fetch_add(1, Ordering::SeqCst);
        let stream = futures::stream::iter(self.updates.clone().into_iter().map(Ok));
        if let Some(notify) = &self.hang {
            notify.notify_one();
            return Ok(Box::pin(stream.chain(futures::stream::pending())));
        }
        if self.fail {
            return Ok(Box::pin(stream.chain(futures::stream::once(async {
                Err(agent_framework_core::error::Error::service(
                    "503 Service Unavailable",
                ))
            }))));
        }
        Ok(Box::pin(stream))
    }
}

fn thought(text: &str) -> ChatResponseUpdate {
    ChatResponseUpdate {
        model: Some("wire/actual-model".into()),
        contents: vec![Content::TextReasoning(TextReasoningContent {
            text: text.into(),
            ..Default::default()
        })],
        ..Default::default()
    }
}

fn measured() -> ChatResponseUpdate {
    ChatResponseUpdate {
        model: Some("wire/actual-model".into()),
        contents: vec![Content::Usage(UsageContent {
            details: UsageDetails {
                input_token_count: Some(13),
                output_token_count: Some(5),
                ..Default::default()
            },
        })],
        ..Default::default()
    }
}

fn driver(
    updates: Vec<ChatResponseUpdate>,
    fail: bool,
    hang: Option<Arc<tokio::sync::Notify>>,
) -> (FrameworkModelDriver, Arc<AtomicUsize>) {
    let requests = Arc::new(AtomicUsize::new(0));
    let client = Client {
        updates,
        requests: requests.clone(),
        fail,
        hang,
    };
    (
        FrameworkModelDriver::new(Arc::new(client), ModelId("configured-alias".into())),
        requests,
    )
}

fn deltas(
    events: &mut tokio::sync::broadcast::Receiver<SessionEvent>,
) -> Vec<(bool, String, ModelId)> {
    let mut deltas = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let (EventBody::ModelStreamDelta { text, thought, .. }, Actor::Agent { model, .. }) =
            (event.body, event.actor)
        {
            deltas.push((thought, text, model));
        }
    }
    deltas
}

#[tokio::test]
async fn native_thought_and_answer_channels_keep_order_identity_and_coalescing() {
    let (driver, _) = driver(
        vec![
            thought("PRIVATE-"),
            thought("THINKING"),
            ChatResponseUpdate::text("PUBLIC-"),
            ChatResponseUpdate::text("ANSWER"),
            measured(),
        ],
        false,
        None,
    );
    let (runtime, mut events, session) = super::tests::test_runtime();
    let repo = tempfile::tempdir().unwrap();
    let context = RunContext::new(
        session,
        RunId::new(),
        "answer",
        AgentMode::Build,
        repo.path(),
        repo.path(),
    );
    let result = runtime
        .execute_run(&driver, context, CancellationToken::never())
        .await
        .unwrap();
    assert!(matches!(
        result.disposition,
        RunDisposition::Completed { .. }
    ));
    let deltas = deltas(&mut events);
    assert_eq!(
        deltas,
        [
            (
                true,
                "PRIVATE-THINKING".into(),
                ModelId("wire/actual-model".into())
            ),
            (
                false,
                "PUBLIC-ANSWER".into(),
                ModelId("wire/actual-model".into())
            )
        ]
    );
}

#[tokio::test]
async fn native_thought_only_and_empty_responses_fail_with_actual_usage_and_identity() {
    for updates in [
        vec![thought("PRIVATE-THINKING"), measured()],
        vec![measured()],
    ] {
        let (driver, requests) = driver(updates, false, None);
        let (runtime, mut events, session) = super::tests::test_runtime();
        let repo = tempfile::tempdir().unwrap();
        let context = RunContext::new(
            session,
            RunId::new(),
            "answer",
            AgentMode::Build,
            repo.path(),
            repo.path(),
        );
        let result = runtime
            .execute_run(&driver, context, CancellationToken::never())
            .await
            .unwrap();
        assert!(
            matches!(result.disposition, RunDisposition::Failed { ref reason, .. } if reason.contains("no answer or tool call") && reason.contains("wire/actual-model"))
        );
        assert_eq!(
            result.usage.unwrap(),
            ModelUsage {
                prompt_tokens: Some(13),
                completion_tokens: Some(5),
                cost_micros: None
            }
        );
        assert_eq!(requests.load(Ordering::SeqCst), 1);
        assert!(deltas(&mut events)
            .iter()
            .all(|(thought, _, model)| *thought && model.0 == "wire/actual-model"));
    }
}

struct EmptyAfterRead {
    requests: AtomicUsize,
    recover: bool,
}

#[async_trait]
impl ModelDriver for EmptyAfterRead {
    fn model_id(&self) -> ModelId {
        ModelId("interrupted-model".into())
    }

    async fn next_step(
        &self,
        transcript: &[TurnItem],
        _: &[ToolDefinition],
        _: &mut dyn DeltaSink,
    ) -> anyhow::Result<StepOutcome> {
        match self.requests.fetch_add(1, Ordering::SeqCst) {
            0 => Ok(StepOutcome::unmeasured(ModelStep::CallTool {
                tool: ReadFile::NAME.into(),
                args: json!({"path":"example.txt"}),
            })),
            2 if self.recover => {
                assert!(
                    matches!(transcript.last(), Some(TurnItem::Steering(s)) if s.contains("no public answer"))
                );
                Ok(StepOutcome::unmeasured(ModelStep::Finish {
                    summary: "Read the example.".into(),
                }))
            }
            _ => Err(ModelResponseFailure {
                problem: ResponseProblem::Empty,
                message: "no answer or tool call".into(),
                usage: Some(ModelUsage {
                    completion_tokens: Some(7),
                    ..Default::default()
                }),
            }
            .into()),
        }
    }
}

#[tokio::test]
async fn empty_reply_after_real_work_retries_once_without_replaying_the_tool() {
    for recover in [true, false] {
        let (runtime, mut events, session) = super::tests::test_runtime();
        let repo = tempfile::tempdir().unwrap();
        std::fs::write(repo.path().join("example.txt"), "example").unwrap();
        let context = RunContext::new(
            session,
            RunId::new(),
            "Read example.txt",
            AgentMode::Build,
            repo.path(),
            repo.path(),
        );
        let driver = EmptyAfterRead {
            requests: AtomicUsize::new(0),
            recover,
        };
        let result = runtime
            .execute_run(&driver, context, CancellationToken::never())
            .await
            .unwrap();
        assert_eq!(
            matches!(result.disposition, RunDisposition::Completed { .. }),
            recover
        );
        assert_eq!(driver.requests.load(Ordering::SeqCst), 3);
        assert_eq!(
            result.usage.unwrap().completion_tokens,
            Some(if recover { 7 } else { 14 })
        );
        let mut reads = 0;
        let mut retries = 0;
        while let Ok(event) = events.try_recv() {
            match event.body {
                EventBody::ToolStarted { tool, .. } if tool == ReadFile::NAME => reads += 1,
                EventBody::ModelRetrying { .. } => retries += 1,
                _ => {}
            }
        }
        assert_eq!((reads, retries), (1, 1));
    }
}

struct XmlClient {
    calls: AtomicUsize,
    public_text: bool,
}

#[async_trait]
impl ChatClient for XmlClient {
    async fn get_response(
        &self,
        _: Vec<Message>,
        _: ChatOptions,
    ) -> agent_framework_core::error::Result<ChatResponse> {
        unreachable!()
    }

    async fn get_streaming_response(
        &self,
        messages: Vec<Message>,
        _: ChatOptions,
    ) -> agent_framework_core::error::Result<ChatStream> {
        if self.calls.fetch_add(1, Ordering::SeqCst) > 0 {
            assert!(messages.last().unwrap().text().contains("could not decode"));
            return Ok(Box::pin(futures::stream::iter([Ok(
                ChatResponseUpdate::text("Unable to complete the edit."),
            )])));
        }
        let call = Content::FunctionCall(FunctionCallContent::new(
            "partial",
            "workspace__write_file",
            Some(FunctionArguments::Raw(
                r#"{"path":"unexpected","content":"partial"}"#.into(),
            )),
        ));
        let mut updates = vec![Ok(ChatResponseUpdate {
            contents: vec![call],
            ..Default::default()
        })];
        if self.public_text {
            updates.push(Ok(ChatResponseUpdate::text("Already visible")));
        }
        updates.push(Err(agent_framework_core::error::Error::service(
            "local Ollama error: XML syntax error on line 5: unexpected EOF",
        )));
        Ok(Box::pin(futures::stream::iter(updates)))
    }
}

#[tokio::test]
async fn ollama_xml_error_discards_partial_calls_and_recovers_only_before_public_output() {
    for public_text in [false, true] {
        let client = Arc::new(XmlClient {
            calls: AtomicUsize::new(0),
            public_text,
        });
        let mut driver = FrameworkModelDriver::new(client.clone(), ModelId("local".into()));
        driver.wire_names = WireNames::Ollama;
        let (runtime, mut events, session) = super::tests::test_runtime();
        let repo = tempfile::tempdir().unwrap();
        let run = RunContext::new(
            session,
            RunId::new(),
            "Edit the fixture",
            AgentMode::Build,
            repo.path(),
            repo.path(),
        );
        let result = runtime
            .execute_run(&driver, run, CancellationToken::never())
            .await
            .unwrap();
        assert_eq!(
            matches!(result.disposition, RunDisposition::Completed { .. }),
            !public_text
        );
        assert_eq!(
            client.calls.load(Ordering::SeqCst),
            if public_text { 1 } else { 2 }
        );
        assert!(!repo.path().join("unexpected").exists());
        while let Ok(event) = events.try_recv() {
            assert!(!matches!(event.body, EventBody::ToolStarted { .. }));
        }
    }
}

#[tokio::test]
async fn native_parallel_tools_keep_only_public_preface() {
    let calls = ["workspace.read_file", "workspace.list_directory"]
        .into_iter()
        .enumerate()
        .map(|(index, tool)| {
            Content::FunctionCall(FunctionCallContent::new(
                format!("call-{index}"),
                tool,
                Some(FunctionArguments::Raw(json!({"path":"."}).to_string())),
            ))
        })
        .collect();
    let (driver, _) = driver(
        vec![
            thought("PRIVATE-THINKING"),
            ChatResponseUpdate::text("PUBLIC-PREFACE"),
            ChatResponseUpdate {
                contents: calls,
                ..Default::default()
            },
            measured(),
        ],
        false,
        None,
    );
    let mut sink = NullDeltaSink;
    let outcome = driver
        .next_step(&[TurnItem::Objective("inspect".into())], &[], &mut sink)
        .await
        .unwrap();
    assert_eq!(outcome.preface.as_deref(), Some("PUBLIC-PREFACE"));
    assert!(
        matches!(outcome.step, ModelStep::CallTool { ref tool, .. } if tool == "workspace.read_file")
    );
    assert_eq!(outcome.extra_calls.len(), 1);
    assert_eq!(outcome.extra_calls[0].tool, "workspace.list_directory");
}

#[tokio::test]
async fn native_published_thought_vetoes_transient_retry() {
    let (driver, requests) = driver(vec![thought("PRIVATE-THINKING")], true, None);
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut sink = ChannelSink { tx };
    assert!(driver
        .next_step(&[TurnItem::Objective("answer".into())], &[], &mut sink)
        .await
        .is_err());
    assert_eq!(requests.load(Ordering::SeqCst), 1);
    let mut thought = String::new();
    while let Ok(event) = rx.try_recv() {
        if let SinkEvent::Text {
            chunk,
            thought: true,
        } = event
        {
            thought.push_str(&chunk);
        }
    }
    assert_eq!(thought, "PRIVATE-THINKING");
}

#[tokio::test]
async fn native_cancellation_flushes_pending_thought_without_public_reply() {
    let notify = Arc::new(tokio::sync::Notify::new());
    let (driver, _) = driver(
        vec![thought("PRIVATE-THINKING")],
        false,
        Some(notify.clone()),
    );
    let (runtime, mut events, session) = super::tests::test_runtime();
    let repo = tempfile::tempdir().unwrap();
    let context = RunContext::new(
        session,
        RunId::new(),
        "answer",
        AgentMode::Build,
        repo.path(),
        repo.path(),
    );
    let (handle, token) = cancellation();
    let (result, ()) = tokio::join!(runtime.execute_run(&driver, context, token), async {
        notify.notified().await;
        handle.cancel();
    });
    assert!(matches!(
        result.unwrap().disposition,
        RunDisposition::Cancelled { .. }
    ));
    assert_eq!(
        deltas(&mut events),
        [(
            true,
            "PRIVATE-THINKING".into(),
            ModelId("wire/actual-model".into())
        )]
    );
}

#[tokio::test]
async fn local_aliases_reach_ollama_and_replay_a_real_scoped_read() {
    verify_local_scoped_read("fixture", false).await;
    verify_local_scoped_read("qwen3.5:2b", false).await;
    verify_local_scoped_read("qwen3.5:2b", true).await;
}

async fn verify_local_scoped_read(model: &'static str, fail_native: bool) {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, Request, ResponseTemplate};

    let server = MockServer::start().await;
    let expected_requests = if fail_native { 4u64 } else { 2 };
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .respond_with(move |request: &Request| {
            let body: Value = request.body_json().unwrap();
            let results = body["messages"].as_array().unwrap()
                .iter().filter(|msg| msg["role"] == "tool").count();
            if fail_native && body.get("tools").is_some() && results == 1 {
                return ResponseTemplate::new(200).set_body_raw(concat!(
                    "{\"model\":\"fixture\",\"message\":{\"tool_calls\":[{\"function\":{\"name\":\"workspace__read_file\",\"arguments\":{\"path\":\"discarded\"}}}]},\"done\":false}\n",
                    "{\"error\":\"XML syntax error on line 3: element <function> closed by </parameter>\"}\n"
                ), "application/x-ndjson");
            }
            let message = if body.get("format").is_some() {
                let decision = if results == 2 {
                    json!({"answer":"Read the source."})
                } else {
                    json!({"tool":"workspace__list_directory","arguments":{"path":"."}})
                };
                json!({"content":decision.to_string()})
            } else if results > 0 {
                json!({"content":"Read the source."})
            } else {
                json!({"tool_calls":[{"function":{"name":"workspace__read_file","arguments":{"path":"example.txt"}}}]})
            };
            ResponseTemplate::new(200).set_body_raw(
                format!("{}\n", json!({"model":"fixture","message":message,"done":true})),
                "application/x-ndjson",
            )
        })
        .up_to_n_times(expected_requests)
        .expect(expected_requests)
        .mount(&server).await;

    let id = ModelId("ollama/fixture".into());
    let registry = ModelRegistry::new([crate::models::ModelConfig {
        id: id.clone(),
        provider: "openai-compatible".into(),
        provider_id: Some("ollama".into()),
        base_url: server.uri(),
        model: model.into(),
        api_key_env: String::new(),
        context_tokens: None,
    }]);
    let driver = FrameworkModelDriver::from_registry(&registry, id)
        .await
        .unwrap();
    let (runtime, mut events, session) = super::tests::test_runtime();
    let repo = tempfile::tempdir().unwrap();
    let source = "Literal workspace.read_file from the repository.";
    std::fs::write(repo.path().join("example.txt"), source).unwrap();
    let context = RunContext::new(
        session,
        RunId::new(),
        "Read example.txt",
        AgentMode::Ask,
        repo.path(),
        repo.path(),
    );
    let result = runtime
        .execute_run(&driver, context, CancellationToken::never())
        .await
        .unwrap();
    assert!(matches!(
        result.disposition,
        RunDisposition::Completed { .. }
    ));
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), expected_requests as usize);
    let first: Value = requests[0].body_json().unwrap();
    assert!(first["tools"].is_array());
    assert!(first.get("format").is_none());
    let body: Value = requests.last().unwrap().body_json().unwrap();
    let messages = body["messages"].as_array().unwrap();
    let observation = messages.iter().find(|msg| msg["role"] == "tool").unwrap();
    assert_eq!(observation["tool_name"], "workspace__read_file");
    assert!(observation["content"].as_str().unwrap().contains(source));
    if fail_native {
        let retry: Value = requests[2].body_json().unwrap();
        assert!(retry["format"].is_object());
        assert!(retry.get("tools").is_none());
        assert!(!retry.to_string().contains("discarded"));
        assert!(body.get("tools").is_none());
        assert!(body["format"].is_object());
        let previous = messages
            .iter()
            .find(|message| message["role"] == "assistant")
            .unwrap();
        let decision: Value = serde_json::from_str(previous["content"].as_str().unwrap()).unwrap();
        assert_eq!(
            decision,
            json!({"tool":"workspace__read_file","arguments":{"path":"example.txt"}})
        );
    } else {
        let tools = body["tools"].as_array().unwrap();
        let read = tools
            .iter()
            .find(|tool| tool["function"]["name"] == "workspace__read_file")
            .unwrap();
        assert_eq!(read["function"]["parameters"]["required"], json!(["path"]));
        assert!(!tools
            .iter()
            .any(|tool| tool["function"]["name"] == "workspace__write_file"));
        assert!(messages[0]["content"]
            .as_str()
            .unwrap()
            .contains("workspace__read_file"));
        let previous = messages
            .iter()
            .find_map(|msg| msg.get("tool_calls"))
            .unwrap();
        assert_eq!(previous[0]["function"]["name"], "workspace__read_file");
        assert_eq!(
            previous[0]["function"]["arguments"],
            json!({"path":"example.txt"})
        );
        assert_eq!(observation["tool_call_id"], previous[0]["id"]);
    }
    let mut completed = Vec::new();
    let mut switches = 0;
    while let Ok(event) = events.try_recv() {
        match event.body {
            EventBody::ToolCompleted { tool, .. } => completed.push(tool),
            EventBody::ModelRetrying { message, .. }
                if message == QWEN_STRUCTURED_TOOL_FALLBACK =>
            {
                switches += 1
            }
            _ => {}
        }
    }
    assert_eq!(switches, u32::from(fail_native));
    let mut expected = vec!["workspace.read_file"];
    if fail_native {
        expected.push("workspace.list_directory");
    }
    assert_eq!(completed, expected);
}
