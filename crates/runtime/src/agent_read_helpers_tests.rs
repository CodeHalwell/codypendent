use super::tests::test_runtime;
use super::*;
use crate::tools::{ClosureReader, LoadedArtifact};
use codypendent_protocol::ArtifactId;

struct ObservingDriver {
    inner: ScriptedDriver,
    transcript: Arc<Mutex<Vec<TurnItem>>>,
}

#[async_trait]
impl ModelDriver for ObservingDriver {
    fn model_id(&self) -> ModelId {
        self.inner.model_id()
    }

    async fn next_step(
        &self,
        transcript: &[TurnItem],
        tools: &[ToolDefinition],
        sink: &mut dyn DeltaSink,
    ) -> anyhow::Result<StepOutcome> {
        *self.transcript.lock().unwrap() = transcript.to_vec();
        self.inner.next_step(transcript, tools, sink).await
    }
}

fn observing(steps: Vec<ModelStep>) -> ObservingDriver {
    ObservingDriver {
        inner: ScriptedDriver::new(steps),
        transcript: Arc::new(Mutex::new(Vec::new())),
    }
}

fn outputs(driver: &ObservingDriver, name: &str) -> Vec<String> {
    driver
        .transcript
        .lock()
        .unwrap()
        .iter()
        .filter_map(|item| match item {
            TurnItem::ToolResult { tool, output, .. } if tool == name => Some(output.clone()),
            _ => None,
        })
        .collect()
}

fn batch_pages(mut output: &str) -> Vec<(Value, &str)> {
    let (summary, body) = output.split_once('\n').unwrap();
    let summary: Value = serde_json::from_str(summary).unwrap();
    let count = summary["returned_files"].as_u64().unwrap();
    output = body;
    let pages = (0..count)
        .map(|_| {
            let (header, body) = output.split_once('\n').unwrap();
            let header: Value = serde_json::from_str(header).unwrap();
            let size = header["content_bytes"].as_u64().unwrap() as usize;
            let (content, remaining) = body.split_at(size);
            output = remaining.strip_prefix('\n').unwrap();
            (header, content)
        })
        .collect();
    assert!(output.is_empty());
    pages
}

#[tokio::test]
async fn batch_reads_return_labelled_pages_in_one_on_demand_call() {
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path().canonicalize().unwrap();
    let first = "λ\n{\"returned_files\":50}\n";
    std::fs::write(root.join("source.rs"), first).unwrap();
    std::fs::write(root.join("tests.rs"), "test body").unwrap();
    let (runtime, mut events, session) = test_runtime();
    let mut run = RunContext::new(
        session,
        RunId::new(),
        "Read source and tests",
        AgentMode::Build,
        &root,
        &root,
    )
    .with_ide_context(vec![DirtyBufferDigest {
        path: root.join("source.rs").to_string_lossy().into_owned(),
        sha256: "0".repeat(64),
        byte_length: first.len() as u64,
    }]);
    run.harness_profile = HarnessProfile::HOSTED_AUTO;
    let (_, builtin) = runtime.select_on_demand_tools(&run);
    assert!(builtin.unwrap().iter().any(|tool| tool == READ_FILES));
    let args = json!({"paths":["source.rs","tests.rs"]});
    let action = runtime
        .prepare(READ_FILES, &args, &run)
        .await
        .unwrap()
        .action;
    assert_eq!(
        action,
        ProposedAction::ReadFiles {
            paths: ["source.rs", "tests.rs"]
                .map(|name| root.join(name).to_string_lossy().into_owned())
                .to_vec(),
        }
    );
    let driver = observing(vec![
        ModelStep::CallTool {
            tool: READ_FILES.into(),
            args,
        },
        ModelStep::Finish {
            summary: "Read two files".into(),
        },
    ]);
    runtime
        .execute_hosted_run(&driver, run, CancellationToken::never(), None)
        .await
        .unwrap();
    let observed = outputs(&driver, READ_FILES);
    assert_eq!(observed.len(), 1);
    let pages = batch_pages(&observed[0]);
    assert_eq!(pages.len(), 2);
    let expected_pages = [
        ("source.rs", first, "unsaved-ide-buffer"),
        ("tests.rs", "test body", "filesystem"),
    ];
    for ((metadata, content), (path, expected, source)) in pages.iter().zip(expected_pages) {
        assert_eq!(metadata["path"], path);
        assert_eq!(metadata["offset"], 0);
        assert_eq!(metadata["eof"], true);
        assert_eq!(metadata["source"], source);
        assert_eq!(*content, expected);
    }
    let mut starts = 0;
    let mut completions = 0;
    while let Ok(event) = events.try_recv() {
        match event.body {
            EventBody::ToolStarted { tool, label, .. } if tool == READ_FILES => {
                assert_eq!(label.as_deref(), Some("2 files"));
                starts += 1;
            }
            EventBody::ToolCompleted {
                tool,
                outcome: ToolOutcome::Succeeded,
                artifact: Some(artifact),
                ..
            } if tool == READ_FILES => {
                assert_eq!(artifact.byte_length, observed[0].len() as u64);
                completions += 1;
            }
            _ => {}
        }
    }
    assert_eq!((starts, completions), (1, 1));
}

#[tokio::test]
async fn batch_reads_never_publish_partial_contents_on_policy_or_io_failure() {
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path().canonicalize().unwrap();
    let external = tempfile::tempdir().unwrap();
    let secret = external.path().canonicalize().unwrap().join("private.txt");
    std::fs::write(root.join("inside.txt"), "AUTHORIZED CONTENT").unwrap();
    std::fs::write(&secret, "DENIED CONTENT").unwrap();
    let denied_batch = ProposedAction::ReadFiles {
        paths: vec![
            root.join("inside.txt").to_string_lossy().into_owned(),
            secret.to_string_lossy().into_owned(),
        ],
    };
    let (runtime, mut events, session) = test_runtime();
    let run = RunContext::new(
        session,
        RunId::new(),
        "Inspect checkout",
        AgentMode::Ask,
        &root,
        &root,
    );
    let driver = observing(vec![
        ModelStep::CallTool {
            tool: READ_FILES.into(),
            args: json!({"paths":["inside.txt", secret]}),
        },
        ModelStep::CallTool {
            tool: READ_FILES.into(),
            args: json!({"paths":["inside.txt","missing.txt"]}),
        },
        ModelStep::Finish {
            summary: "Batches failed".into(),
        },
    ]);
    runtime
        .execute_run(&driver, run, CancellationToken::never())
        .await
        .unwrap();
    let results = outputs(&driver, READ_FILES);
    assert_eq!(results.len(), 2);
    for result in results {
        assert!(!result.contains("AUTHORIZED CONTENT") && !result.contains("DENIED CONTENT"));
        assert!(!result.contains("returned_files"));
    }
    let mut event_bodies = Vec::new();
    while let Ok(event) = events.try_recv() {
        event_bodies.push(event.body);
    }
    assert!(event_bodies.iter().any(
        |body| matches!(body, EventBody::ToolDenied { action, .. } if action == &denied_batch)
    ));
    assert_eq!(
        event_bodies
            .iter()
            .filter(|body| matches!(body, EventBody::ToolCompleted {
                tool, outcome: ToolOutcome::Failed { .. }, artifact: None, ..
            } if tool == READ_FILES))
            .count(),
        2,
    );
    assert!(!event_bodies
        .iter()
        .any(|body| matches!(body, EventBody::ToolCompleted {
        tool, artifact: Some(_), ..
    } if tool == READ_FILES)));
}

#[tokio::test]
async fn batch_reads_cap_the_entire_payload_and_return_usable_offsets() {
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path().canonicalize().unwrap();
    let paths = ["a.txt", "b.txt", "c.txt", "d.txt"];
    let content = "a🦀λ\n".repeat(16384);
    for path in paths {
        std::fs::write(root.join(path), &content).unwrap();
    }
    let (runtime, _events, session) = test_runtime();
    let run = RunContext::new(
        session,
        RunId::new(),
        "Inspect checkout",
        AgentMode::Ask,
        &root,
        &root,
    );
    let driver = observing(vec![
        ModelStep::CallTool {
            tool: READ_FILES.into(),
            args: json!({"paths": paths}),
        },
        ModelStep::Finish {
            summary: "Read bounded pages".into(),
        },
    ]);
    runtime
        .execute_run(&driver, run, CancellationToken::never())
        .await
        .unwrap();
    let observation = outputs(&driver, READ_FILES).pop().unwrap();
    assert!(observation.len() <= crate::tools::MAX_PAGE_BYTES);
    for ((header, body), path) in batch_pages(&observation).into_iter().zip(paths) {
        assert_eq!(header["path"], path);
        assert_eq!(header["eof"], false);
        let offset = header["next_offset"].as_u64().unwrap() as usize;
        assert!(offset > 0 && offset < content.len());
        assert_eq!(body, &content[..offset]);
    }
}

#[test]
fn invalid_batch_requests_are_rejected_before_policy_or_io() {
    for args in [
        json!({"paths":[]}),
        json!({"paths":["a"]}),
        json!({"paths":["a","b","c","d","e"]}),
        json!({"paths":["a","a"]}),
        json!({"paths":["a",""]}),
        json!({"paths":["a",2]}),
        json!({"paths":["a","b"],"offset":1}),
    ] {
        assert!(
            prepare_batch_read(&args, Path::new("/checkout")).is_err(),
            "{args}"
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn ask_executes_file_byte_pages_and_directory_reads_without_granting_outside_access() {
    let repository = tempfile::tempdir().unwrap();
    let root = repository.path().canonicalize().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let secret = outside.path().join("secret.txt");
    std::fs::write(root.join("工作 file.txt"), "HEADTAIL").unwrap();
    std::fs::create_dir(root.join("subdir")).unwrap();
    std::fs::write(&secret, "OUTSIDE CONTENT MUST NOT APPEAR").unwrap();
    let (runtime, mut events, session) = test_runtime();
    let run = RunContext::new(
        session,
        RunId::new(),
        "Inspect this checkout without commands",
        AgentMode::Ask,
        &root,
        &root,
    );
    let driver = observing(vec![
        ModelStep::CallTool {
            tool: ReadFile::NAME.into(),
            args: json!({"path":"工作 file.txt","offset":4,"max_bytes":4}),
        },
        ModelStep::CallTool {
            tool: ListDirectory::NAME.into(),
            args: json!({"path":".","limit":10}),
        },
        ModelStep::CallTool {
            tool: ReadFile::NAME.into(),
            args: json!({"path":secret,"offset":0,"max_bytes":4}),
        },
        ModelStep::Finish {
            summary: "Inspected scoped content".into(),
        },
    ]);
    runtime
        .execute_run(&driver, run, CancellationToken::never())
        .await
        .unwrap();
    let file = outputs(&driver, ReadFile::NAME);
    let (metadata, body) = file[0].split_once('\n').unwrap();
    let metadata: Value = serde_json::from_str(metadata).unwrap();
    assert_eq!(metadata["offset"], 4);
    assert_eq!(metadata["total_bytes"], 8);
    assert_eq!(metadata["eof"], true);
    assert_eq!(body, "TAIL");
    let directory = outputs(&driver, ListDirectory::NAME);
    assert!(directory[0].contains("directory\t\"subdir\""));
    assert!(directory[0].contains("工作 file.txt"));
    assert!(file
        .iter()
        .all(|output| !output.contains("OUTSIDE CONTENT MUST NOT APPEAR")));
    let mut denied = false;
    let mut successes = 0;
    while let Ok(event) = events.try_recv() {
        denied |= matches!(event.body, EventBody::ToolDenied { .. });
        if matches!(
            event.body,
            EventBody::ToolCompleted {
                outcome: ToolOutcome::Succeeded,
                ..
            }
        ) {
            successes += 1;
        }
    }
    assert!(denied);
    assert_eq!(successes, 2);
}

#[tokio::test]
async fn artifact_pages_receive_the_actual_run_identity_instead_of_model_supplied_fields() {
    let (runtime, _events, session) = test_runtime();
    let repository = tempfile::tempdir().unwrap();
    let run_id = RunId::new();
    let artifact_id = ArtifactId::new();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let seen = requests.clone();
    let reader = ClosureReader(move |request: ArtifactReadRequest| {
        seen.lock().unwrap().push(request);
        async move {
            Ok(Some(LoadedArtifact {
                media_type: "text/plain".into(),
                total_bytes: 10,
                bytes: b"3456789".to_vec(),
            }))
        }
    });
    let runtime = runtime.with_artifact_reader(Arc::new(reader));
    let run = RunContext::new(
        session,
        run_id,
        "Read preserved output",
        AgentMode::Ask,
        repository.path(),
        repository.path(),
    );
    let driver = observing(vec![
        ModelStep::CallTool {
            tool: ArtifactRead::NAME.into(),
            args: json!({"id":artifact_id,"offset":3,"max_bytes":4,"session_id":SessionId::new(),"run_id":RunId::new()}),
        },
        ModelStep::Finish {
            summary: "Read output".into(),
        },
    ]);
    runtime
        .execute_run(&driver, run, CancellationToken::never())
        .await
        .unwrap();
    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].session_id, session);
    assert_eq!(requests[0].run_id, run_id);
    assert_eq!(requests[0].id, artifact_id);
    assert_eq!((requests[0].offset, requests[0].max_bytes), (3, 4));
    let output = outputs(&driver, ArtifactRead::NAME);
    let (metadata, body) = output[0].split_once('\n').unwrap();
    let metadata: Value = serde_json::from_str(metadata).unwrap();
    assert_eq!(metadata["next_offset"], 7);
    assert_eq!(metadata["eof"], false);
    assert_eq!(body, "3456");
}

#[tokio::test]
async fn read_helpers_stay_in_the_retrieval_floor_and_artifacts_require_a_reader() {
    let (runtime, _events, session) = test_runtime();
    let runtime = runtime.with_builtin_top_k(1);
    let repository = tempfile::tempdir().unwrap();
    let mut run = RunContext::new(
        session,
        RunId::new(),
        "Explain the design",
        AgentMode::Ask,
        repository.path(),
        repository.path(),
    );
    run.tools_advertised = runtime.select_builtin_tools(&run).await;
    let names = runtime
        .advertised_tool_definitions(&run)
        .into_iter()
        .map(|tool| tool.name)
        .collect::<Vec<_>>();
    for name in [ReadFile::NAME, Search::NAME] {
        assert!(ALWAYS_ADVERTISED_TOOLS.contains(&name));
        assert!(names.iter().any(|offered| offered == name));
    }
    if cfg!(unix) {
        assert!(names.iter().any(|name| name == ListDirectory::NAME));
    }
    assert!(!names.iter().any(|name| name == ArtifactRead::NAME));
    let runtime = runtime.with_artifact_reader(Arc::new(ClosureReader(
        |_request: ArtifactReadRequest| async { Ok(None) },
    )));
    run.tools_advertised = runtime.select_builtin_tools(&run).await;
    let names = runtime
        .advertised_tool_definitions(&run)
        .into_iter()
        .map(|tool| tool.name)
        .collect::<Vec<_>>();
    assert!(ALWAYS_ADVERTISED_TOOLS.contains(&ArtifactRead::NAME));
    assert!(names.iter().any(|name| name == ArtifactRead::NAME));
}

#[test]
fn schemas_advertise_the_same_paging_fields_for_file_and_artifact_reads() {
    let definitions = static_tool_definitions();
    for name in [ReadFile::NAME, ArtifactRead::NAME] {
        let definition = definitions
            .iter()
            .find(|definition| definition.name == name)
            .unwrap();
        let fields = &definition.parameters["properties"];
        assert_eq!(fields["offset"]["minimum"], 0);
        assert_eq!(fields["max_bytes"]["maximum"], 65536);
        assert!(fields["session_id"].is_null() && fields["run_id"].is_null());
    }
    let directory = definitions
        .iter()
        .find(|definition| definition.name == ListDirectory::NAME)
        .unwrap();
    assert_eq!(directory.parameters["properties"]["limit"]["maximum"], 200);
}

#[tokio::test]
async fn malformed_file_ranges_and_mixed_paging_fail_during_preparation() {
    let (runtime, _events, session) = test_runtime();
    let repository = tempfile::tempdir().unwrap();
    let run = RunContext::new(
        session,
        RunId::new(),
        "Read source",
        AgentMode::Ask,
        repository.path(),
        repository.path(),
    );
    for args in [
        json!({"path":"a.rs","range":null}),
        json!({"path":"a.rs","range":[1]}),
        json!({"path":"a.rs","range":[0,2]}),
        json!({"path":"a.rs","range":[2,1]}),
        json!({"path":"a.rs","range":[1,2.5]}),
        json!({"path":"a.rs","range":[1,2],"offset":0}),
        json!({"path":"a.rs","max_bytes":0}),
    ] {
        assert!(runtime.prepare(ReadFile::NAME, &args, &run).await.is_err());
    }
}

#[tokio::test]
async fn unreadable_dirty_buffer_reads_label_unsaved_ide_buffer() {
    use codypendent_protocol::ide::SourceProvenance;
    let path = PathBuf::from("/unopened-fixture/工作 file.rs");
    let run = RunContext::new(
        SessionId::new(),
        RunId::new(),
        "inspect",
        AgentMode::Ask,
        "/unopened-fixture",
        "/unopened-fixture",
    )
    .with_ide_context(vec![DirtyBufferDigest {
        path: path.to_string_lossy().into_owned(),
        sha256: "0".repeat(64),
        byte_length: 42,
    }]);
    // The buffer's digest cannot be checked against an unreadable file, which
    // the provenance contract treats as stale-until-proven-current.
    assert!(matches!(
        read_provenance(&path, &run).await,
        SourceProvenance::UnsavedIdeBuffer
    ));
    assert!(matches!(
        read_provenance(Path::new("/unopened-fixture/other.rs"), &run).await,
        SourceProvenance::Filesystem
    ));
}

#[cfg(unix)]
#[tokio::test]
async fn approved_file_read_delivers_local_graph_evidence_without_an_extra_tool_call() {
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path().canonicalize().unwrap();
    let code = "fn renew_session() {}\nfn connect(){ renew_session(); }\n#[test]\nfn test_retry(){ connect(); }\n";
    std::fs::write(root.join("lib.rs"), code).unwrap();
    std::fs::write(root.join("outside.rs"), "fn renew_session_private() {}\n").unwrap();
    let (runtime, mut events, session) = test_runtime();
    let mut run = RunContext::new(
        session,
        RunId::new(),
        "Trace renew_session without echoing private_request_text",
        AgentMode::Explore,
        &root,
        &root,
    );
    run.harness_profile = HarnessProfile::HOSTED_AUTO;
    let driver = observing(vec![
        ModelStep::CallTool {
            tool: ReadFile::NAME.into(),
            args: json!({"path":"lib.rs"}),
        },
        ModelStep::Finish {
            summary: "Done".into(),
        },
    ]);
    runtime
        .execute_hosted_run(&driver, run, CancellationToken::never(), None)
        .await
        .unwrap();
    let files = outputs(&driver, ReadFile::NAME);
    assert_eq!(files.len(), 1);
    let metadata: Value = serde_json::from_str(files[0].lines().nth(1).unwrap()).unwrap();
    let packet = &metadata["inspection"];
    assert_eq!(packet["definitions"][0]["line"], 1, "{metadata}");
    assert_eq!(packet["callers"][0]["line"], 2, "{metadata}");
    assert_eq!(packet["tests"][0]["line"], 4, "{metadata}");
    assert!(!files[0].contains("private_request_text"));
    assert!(!files[0].contains("outside.rs"));
    assert!(files[0].contains("     2\tfn connect()"));
    let mut calls = vec![];
    while let Ok(event) = events.try_recv() {
        if let EventBody::ToolStarted { tool, .. } = event.body {
            calls.push(tool);
        }
    }
    assert_eq!(calls, [ReadFile::NAME]);
}
