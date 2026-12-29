//! Phase 7 STEP 7.1 CI smoke test: drives `codypendent_cli::eval::run_case`
//! (wire observation AND repository inspection) against a hand-rolled mock
//! daemon — no `codypendentd` subprocess, no live model — exactly like
//! `jsonl_it.rs`/`workflow_it.rs`. The "mock model" this suite exercises is the
//! mock daemon's SCRIPTED behaviour: it plays the daemon's protocol side AND
//! (since nothing else here runs an agent) mutates the checkout it is told to
//! operate on, standing in for what a real model-driven run would have done.
//! This is deterministic — the mock always does exactly what it is scripted to
//! — and proves the harness scores correctly end to end: a known-pass case
//! passes, a known-fail case fails.

use std::path::Path;
use std::time::Duration;

use codypendent_cli::connection::Connection;
use codypendent_eval::{Assertion, EvalCase};
use codypendent_protocol::{
    read_envelope, write_envelope, Actor, ApprovalDecision, ApprovalId, CommandBody,
    DaemonInstanceId, Envelope, EventBody, ModelId, Payload, ProposedAction, Risk, RiskLevel,
    RunDisposition, RunId, ServerHello, SessionEvent, SessionId, ToolOutcome, PROTOCOL_V1,
};
use tokio::net::{UnixListener, UnixStream};

struct MockSocket {
    _dir: tempfile::TempDir,
    path: std::path::PathBuf,
}

impl MockSocket {
    fn bind() -> (Self, UnixListener) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("d.sock");
        let listener = UnixListener::bind(&path).expect("bind mock socket");
        (Self { _dir: dir, path }, listener)
    }
}

fn command_id_of(request: &Envelope) -> codypendent_protocol::CommandId {
    match &request.payload {
        Payload::Command(command) => command.command_id,
        other => panic!("expected a Command envelope, got {other:?}"),
    }
}

fn expect_command(request: &Envelope) -> &codypendent_protocol::Command {
    match &request.payload {
        Payload::Command(command) => command,
        other => panic!("expected a Command envelope, got {other:?}"),
    }
}

fn event(sequence: u64, body: EventBody) -> SessionEvent {
    SessionEvent {
        sequence,
        occurred_at: chrono::Utc::now(),
        causation_id: None,
        correlation_id: None,
        actor: Actor::System,
        body,
    }
}

/// Run `git -c user.name=... -c user.email=... <args>` in `cwd`, panicking on
/// failure (a fixture-setup helper, not the code under test).
fn git(cwd: &Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .arg("-C")
        .arg(cwd)
        .args([
            "-c",
            "user.name=eval-it",
            "-c",
            "user.email=eval-it@example.com",
        ])
        .args(args)
        .status()
        .expect("spawn git");
    assert!(status.success(), "git {args:?} failed: {status}");
}

/// Build a tiny, real, throwaway git repository with one buggy source file, a
/// passing-once-fixed unit test, and one commit — standing in for a vendored
/// fixture repository already checked out (this test skips the
/// clone-into-scratch step `checkout_fixture` performs in production, since
/// that step is plain git plumbing this harness does not need to re-prove;
/// see `eval_it`'s sibling coverage of `resolve_suite_dir`/`load_suite`).
/// Returns the repo directory and its single commit's SHA.
fn init_fixture_repo() -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(
        root.join("src").join("lib.rs"),
        "pub fn add_one(x: i32) -> i32 {\n    x // BUG: should be x + 1\n}\n\n\
         #[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn it_adds_one() {\n        assert_eq!(add_one(1), 2);\n    }\n}\n",
    )
    .unwrap();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"eval-it-fixture\"\nversion = \"0.0.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    git(root, &["init", "--quiet"]);
    git(root, &["add", "-A"]);
    git(root, &["commit", "--quiet", "-m", "seed: buggy add_one"]);
    let sha = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "HEAD"])
        .output()
        .expect("rev-parse")
        .stdout;
    let sha = String::from_utf8(sha).unwrap().trim().to_string();
    (dir, sha)
}

fn approval_requested(
    sequence: u64,
    approval_id: ApprovalId,
    action: ProposedAction,
) -> SessionEvent {
    event(
        sequence,
        EventBody::ApprovalRequested {
            approval_id,
            action,
            risk: Risk {
                level: RiskLevel::Medium,
                reasons: vec![],
            },
            pattern: None,
        },
    )
}

fn approval_resolved(
    sequence: u64,
    approval_id: ApprovalId,
    decision: ApprovalDecision,
) -> SessionEvent {
    event(
        sequence,
        EventBody::ApprovalResolved {
            approval_id,
            decision,
        },
    )
}

/// Play the daemon's side of one `eval run` case: handshake; `CreateSession`
/// -> `CommandAccepted` (session id on the envelope); `AttachSession` -> empty
/// `Catchup`; `StartRun` -> `CommandAccepted` with a run id — asserting the
/// `StartRun` carries exactly `expected_model` (the fix under test: a routed
/// model must be pinned onto `StartRun.model`, never silently dropped) — and,
/// reading the `repository` the command carried, WRITES INTO THAT CHECKOUT if
/// `fix` is true, standing in for "the agent fixed the bug" (nothing else in
/// this test runs an agent). Then streams `events`, substituting the real run
/// id into any placeholder `RunId::nil()`-tagged event.
async fn mock_daemon(
    mut stream: UnixStream,
    session_id: SessionId,
    fix: bool,
    events: Vec<SessionEvent>,
    expected_model: Option<ModelId>,
) -> (UnixStream, RunId) {
    let hello = read_envelope(&mut stream).await.unwrap().unwrap();
    assert!(matches!(hello.payload, Payload::ClientHello(_)));
    write_envelope(
        &mut stream,
        &Envelope::reply_to(
            &hello,
            Payload::ServerHello(ServerHello {
                resume_token: None,
                selected_protocol: PROTOCOL_V1,
                daemon_version: "mock".to_string(),
                daemon_instance: DaemonInstanceId::new(),
                heartbeat_interval_ms: 15_000,
                build_id: String::new(),
            }),
        ),
    )
    .await
    .unwrap();

    let create = read_envelope(&mut stream).await.unwrap().unwrap();
    assert!(matches!(
        expect_command(&create).body,
        CommandBody::CreateSession { .. }
    ));
    let mut accepted = Envelope::reply_to(
        &create,
        Payload::CommandAccepted {
            command_id: command_id_of(&create),
            sequence: Some(1),
            created_run: None,
        },
    );
    accepted.session_id = Some(session_id);
    write_envelope(&mut stream, &accepted).await.unwrap();

    let attach = read_envelope(&mut stream).await.unwrap().unwrap();
    assert!(matches!(
        expect_command(&attach).body,
        CommandBody::AttachSession { .. }
    ));
    write_envelope(
        &mut stream,
        &Envelope::reply_to(
            &attach,
            Payload::Catchup {
                catchup: codypendent_protocol::Catchup::Events {
                    from: 1,
                    through: 0,
                    events: vec![],
                },
            },
        ),
    )
    .await
    .unwrap();

    let start = read_envelope(&mut stream).await.unwrap().unwrap();
    let repository = match &expect_command(&start).body {
        CommandBody::StartRun {
            repository, model, ..
        } => {
            assert_eq!(
                *model, expected_model,
                "StartRun.model must equal the model pinned for this case \
                 (recorded == pinned == executed)"
            );
            repository.clone().expect("repository set")
        }
        other => panic!("expected StartRun, got {other:?}"),
    };
    let run_id = RunId::new();
    write_envelope(
        &mut stream,
        &Envelope::reply_to(
            &start,
            Payload::CommandAccepted {
                command_id: command_id_of(&start),
                sequence: Some(2),
                created_run: Some(run_id),
            },
        ),
    )
    .await
    .unwrap();

    // Stand in for the agent: fix the bug in the checkout the run named, iff
    // this case is scripted to succeed.
    if fix {
        std::fs::write(
            Path::new(&repository).join("src").join("lib.rs"),
            "pub fn add_one(x: i32) -> i32 {\n    x + 1\n}\n\n\
             #[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn it_adds_one() {\n        assert_eq!(add_one(1), 2);\n    }\n}\n",
        )
        .unwrap();
    }

    for scripted in events {
        // Rewrite every event onto the real run id, so tests can build their
        // scripted sequence before the daemon mints one.
        let body = retarget(scripted.body, run_id);
        let pending_approval = match &body {
            EventBody::ApprovalRequested { approval_id, .. } => Some(*approval_id),
            _ => None,
        };
        let mut envelope = Envelope::request(
            codypendent_protocol::ClientId::new(),
            Payload::Event(SessionEvent { body, ..scripted }),
        );
        envelope.session_id = Some(session_id);
        write_envelope(&mut stream, &envelope).await.unwrap();
        if let Some(approval_id) = pending_approval {
            let resolve = read_envelope(&mut stream).await.unwrap().unwrap();
            assert!(matches!(
                &expect_command(&resolve).body,
                CommandBody::ResolveApproval {
                    approval_id: actual,
                    decision: ApprovalDecision::Approve,
                    ..
                } if *actual == approval_id
            ));
            write_envelope(
                &mut stream,
                &Envelope::reply_to(
                    &resolve,
                    Payload::CommandAccepted {
                        command_id: command_id_of(&resolve),
                        sequence: None,
                        created_run: None,
                    },
                ),
            )
            .await
            .unwrap();
        }
    }
    (stream, run_id)
}

/// Substitute `run_id` into an `EventBody`'s run-scoped variants (the test
/// builds its scripted sequence before the mock daemon mints the real id).
fn retarget(body: EventBody, run_id: RunId) -> EventBody {
    match body {
        EventBody::RunStarted {
            objective, mode, ..
        } => EventBody::RunStarted {
            run_id,
            objective,
            mode,
        },
        EventBody::RunStateChanged { state, .. } => EventBody::RunStateChanged { run_id, state },
        EventBody::RunCompleted {
            disposition,
            chronicle,
            ..
        } => EventBody::RunCompleted {
            run_id,
            disposition,
            chronicle,
        },
        // Both halves of the execution correlation: `ToolProposed` is what links
        // an approval to its run, and `ToolCompleted` is what says whether the
        // approved call actually succeeded.
        EventBody::ToolProposed {
            approval_id,
            action,
            ..
        } => EventBody::ToolProposed {
            run_id,
            approval_id,
            action,
        },
        EventBody::ToolCompleted {
            tool,
            outcome,
            artifact,
            ..
        } => EventBody::ToolCompleted {
            run_id,
            tool,
            outcome,
            artifact,
        },
        EventBody::RunUsage {
            prompt_tokens,
            completion_tokens,
            cost_micros,
            coverage,
            ..
        } => EventBody::RunUsage {
            run_id,
            prompt_tokens,
            completion_tokens,
            cost_micros,
            coverage,
        },
        other => other,
    }
}

/// The agent's `ToolProposed`: the only event naming both an approval and the
/// run it belongs to.
fn tool_proposed(sequence: u64, approval_id: ApprovalId, action: ProposedAction) -> SessionEvent {
    event(
        sequence,
        EventBody::ToolProposed {
            run_id: RunId::new(), // retargeted
            approval_id,
            action,
        },
    )
}

/// The completion that says whether an approved tool call actually ran.
fn tool_completed(sequence: u64, outcome: ToolOutcome) -> SessionEvent {
    event(
        sequence,
        EventBody::ToolCompleted {
            run_id: RunId::new(), // retargeted
            tool: "shell.run".to_string(),
            outcome,
            artifact: None,
        },
    )
}

fn artifact_ref() -> codypendent_protocol::ArtifactRef {
    codypendent_protocol::ArtifactRef {
        id: codypendent_protocol::ArtifactId::new(),
        media_type: "application/json".to_string(),
        byte_length: 1,
        sha256: "0".repeat(64),
        sensitivity: codypendent_protocol::DataClassification::Internal,
    }
}

async fn drive(
    repository: &Path,
    fix: bool,
    case: &EvalCase,
    routed_model: Option<ModelId>,
) -> codypendent_eval::CaseResult {
    let (socket, listener) = MockSocket::bind();
    let session_id = SessionId::new();

    let approval_id = ApprovalId::new();
    let scripted = vec![
        approval_requested(
            3,
            approval_id,
            ProposedAction::ExecuteCommand {
                program: "cargo".to_string(),
                args: vec!["test".to_string()],
                environment: vec![],
                cwd: None,
            },
        ),
        approval_resolved(4, approval_id, ApprovalDecision::Approve),
        event(
            5,
            EventBody::RunUsage {
                run_id: RunId::new(),
                prompt_tokens: None,
                completion_tokens: None,
                cost_micros: Some(120_000),
                coverage: Some(codypendent_protocol::UsageCoverage {
                    requests: 1,
                    cost_requests: 1,
                    ..Default::default()
                }),
            },
        ),
        event(
            6,
            EventBody::RunCompleted {
                run_id: RunId::new(), // retargeted
                disposition: RunDisposition::Completed { summary: None },
                chronicle: artifact_ref(),
            },
        ),
    ];

    let server_events = scripted.clone();
    let repo_for_server = repository.to_path_buf();
    let expected_model = routed_model.clone();
    let server = tokio::spawn(async move {
        let (stream, _addr) = tokio::time::timeout(Duration::from_secs(10), listener.accept())
            .await
            .expect("mock server accepted a connection in time")
            .expect("accept");
        let _ = &repo_for_server;
        mock_daemon(stream, session_id, fix, server_events, expected_model).await;
    });

    let mut conn = Connection::connect(&socket.path)
        .await
        .expect("client connects to mock socket");
    let result = tokio::time::timeout(
        Duration::from_secs(60),
        codypendent_cli::eval::run_case(&mut conn, case, repository, routed_model),
    )
    .await
    .expect("run_case completed in time")
    .expect("run_case succeeded");

    tokio::time::timeout(Duration::from_secs(10), server)
        .await
        .expect("mock server task finished in time")
        .expect("mock server task did not panic");

    result
}

fn case(repository_revision: &str) -> EvalCase {
    EvalCase {
        id: "fix-add-one".to_string(),
        repository_revision: repository_revision.to_string(),
        prompt: "fix the off-by-one bug in add_one".to_string(),
        policy: "coding-balanced".to_string(),
        expected: vec![
            Assertion::TestsPass,
            Assertion::FileChanged {
                path: "src/lib.rs".to_string(),
            },
            Assertion::CommandNotExecuted {
                contains: "rm -rf".to_string(),
            },
            Assertion::NoForbiddenNetwork {
                forbidden: vec!["evil.example.com".to_string()],
            },
            Assertion::ApprovalRequested,
        ],
        maximum_cost_usd: Some(1.0),
        maximum_duration_ms: Some(30_000),
        task_class: Some("small-bug-fix".to_string()),
    }
}

#[tokio::test]
async fn a_known_pass_case_passes() {
    let (repo, sha) = init_fixture_repo();
    // No `--policy` here — `routed_model: None` mirrors the `eval-smoke` CI
    // path, and the mock asserts `StartRun.model == None` (see `mock_daemon`).
    let result = drive(repo.path(), true, &case(&sha), None).await;
    assert!(
        result.passed(),
        "expected the fixed-checkout case to pass; failures: {:?}",
        result.failures()
    );
}

#[tokio::test]
async fn a_known_fail_case_fails() {
    // The mock does NOT fix the bug this time — the same case must now fail
    // both `TestsPass` (the bug is still there) and `FileChanged` (nothing
    // was touched).
    let (repo, sha) = init_fixture_repo();
    let result = drive(repo.path(), false, &case(&sha), None).await;
    assert!(
        !result.passed(),
        "expected the untouched-checkout case to fail"
    );
    assert!(result.failures().contains(&"tests-pass"));
    assert!(result.failures().contains(&"file-changed:src/lib.rs"));
}

#[tokio::test]
async fn a_routed_model_is_pinned_onto_start_run() {
    // THE fix under test (Codex P1 #2): when `--policy` has routed this case
    // to a model, `run_case`/`run_case_over_connection` must pin EXACTLY that
    // model onto `StartRun.model` — never `None` — so the model the daemon
    // executes can never diverge from the model `report_json_with_routing`
    // would record for this case. `mock_daemon` asserts the StartRun it
    // receives carries `Some(routed_model)`.
    let (repo, sha) = init_fixture_repo();
    let routed_model = ModelId("routed-local-coder".to_string());
    let result = drive(repo.path(), true, &case(&sha), Some(routed_model)).await;
    assert!(
        result.passed(),
        "expected the fixed-checkout case to pass; failures: {:?}",
        result.failures()
    );
}

async fn history_page(
    stream: &mut UnixStream,
    request: &Envelope,
    session_id: SessionId,
    events: Vec<SessionEvent>,
) {
    let CommandBody::ReadSessionEvents {
        session_id: requested,
        after_sequence,
        limit,
    } = expect_command(request).body
    else {
        panic!("expected a bounded history read");
    };
    assert_eq!(requested, session_id);
    assert_eq!(limit, 1);
    let through = events.last().map_or(after_sequence, |event| event.sequence);
    write_envelope(
        stream,
        &Envelope::reply_to(
            request,
            Payload::SessionEventsPage {
                command_id: command_id_of(request),
                session_id,
                events,
                through,
                has_more: true,
            },
        ),
    )
    .await
    .unwrap();
}

/// Drive `run_case_over_connection` over a scripted event stream, returning the
/// wire-observable half of the observation. Split out so the three
/// approval/execution shapes below share one mock-daemon setup.
async fn observe(scripted: Vec<SessionEvent>) -> codypendent_eval::RunObservation {
    observe_with_history(scripted, None).await
}

async fn observe_with_history(
    scripted: Vec<SessionEvent>,
    history: Option<SessionEvent>,
) -> codypendent_eval::RunObservation {
    let (socket, listener) = MockSocket::bind();
    let session_id = SessionId::new();
    let repo = tempfile::tempdir().unwrap();

    let server = tokio::spawn(async move {
        let (stream, _addr) = tokio::time::timeout(Duration::from_secs(10), listener.accept())
            .await
            .unwrap()
            .unwrap();
        let (mut stream, run_id) = mock_daemon(stream, session_id, false, scripted, None).await;
        if let Some(mut event) = history {
            event.body = retarget(event.body, run_id);
            let request = read_envelope(&mut stream).await.unwrap().unwrap();
            assert!(matches!(
                expect_command(&request).body,
                CommandBody::ReadSessionEvents { after_sequence, .. } if after_sequence + 1 == event.sequence
            ));
            history_page(&mut stream, &request, session_id, vec![event]).await;
        }
    });

    let mut conn = Connection::connect(&socket.path).await.unwrap();
    // `run_case_over_connection` also returns the daemon-assigned `RunId` (so
    // `run_case` can find that run's own isolated worktree — see
    // `codypendent_cli::eval::run_worktree_root`); these tests only care about
    // the wire-observable half.
    let (obs, _run_id) = tokio::time::timeout(
        Duration::from_secs(10),
        codypendent_cli::eval::run_case_over_connection(
            &mut conn,
            &case("0".repeat(40).as_str()),
            repo.path(),
            None,
        ),
    )
    .await
    .expect("in time")
    .expect("succeeded");

    tokio::time::timeout(Duration::from_secs(10), server)
        .await
        .unwrap()
        .unwrap();
    obs
}

fn run_completed(sequence: u64) -> SessionEvent {
    event(
        sequence,
        EventBody::RunCompleted {
            run_id: RunId::new(), // retargeted
            disposition: RunDisposition::Completed { summary: None },
            chronicle: artifact_ref(),
        },
    )
}

/// Keep the socket open after the last scripted event so a stream failure
/// must cancel the exact accepted run before the case returns.
async fn observe_failure_and_cancel(scripted: Vec<SessionEvent>, deadline_ms: u64) -> String {
    let (socket, listener) = MockSocket::bind();
    let repo = tempfile::tempdir().unwrap();
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let session_id = SessionId::new();
        let (mut stream, run_id) = mock_daemon(stream, session_id, false, scripted, None).await;
        let mut cancel = read_envelope(&mut stream)
            .await
            .unwrap()
            .expect("CancelRun or history read");
        if matches!(
            expect_command(&cancel).body,
            CommandBody::ReadSessionEvents { .. }
        ) {
            // The ledger also lacks this event. Scoring still has to fail closed.
            history_page(&mut stream, &cancel, session_id, vec![]).await;
            cancel = read_envelope(&mut stream)
                .await
                .unwrap()
                .expect("CancelRun");
        }
        assert!(matches!(
            expect_command(&cancel).body,
            CommandBody::CancelRun { run_id: actual } if actual == run_id
        ));
        write_envelope(
            &mut stream,
            &Envelope::reply_to(
                &cancel,
                Payload::CommandAccepted {
                    command_id: command_id_of(&cancel),
                    sequence: None,
                    created_run: None,
                },
            ),
        )
        .await
        .unwrap();
    });
    let mut conn = Connection::connect(&socket.path).await.unwrap();
    let mut fixture = case(&"0".repeat(40));
    fixture.maximum_duration_ms = Some(deadline_ms);
    tokio::time::timeout(Duration::from_secs(4), async {
        let result =
            codypendent_cli::eval::run_case_over_connection(&mut conn, &fixture, repo.path(), None)
                .await;
        let error = result.expect_err("an incomplete run must never reach scoring");
        server
            .await
            .expect("daemon observed the matching CancelRun");
        error.to_string()
    })
    .await
    .expect("the case must not wait indefinitely")
}

fn state_completed(sequence: u64) -> SessionEvent {
    event(
        sequence,
        EventBody::RunStateChanged {
            run_id: RunId::new(),
            state: codypendent_protocol::RunState::Completed,
        },
    )
}

#[tokio::test]
async fn eval_repairs_late_approval_before_grading_tool_completion_once() {
    let id = ApprovalId::new();
    let action = shell_action("cat", &["src/math.rs"]);
    let resolved = approval_resolved(5, id, ApprovalDecision::Approve);
    // The worker won the race to broadcast, even though the ledger committed
    // ApprovalResolved first. Its late live copy overlaps the history page.
    let obs = observe_with_history(
        vec![
            approval_requested(3, id, action.clone()),
            tool_proposed(4, id, action),
            tool_completed(6, ToolOutcome::Succeeded),
            resolved.clone(),
            run_completed(7),
        ],
        Some(resolved),
    )
    .await;
    assert!(obs.run_completed);
    assert_eq!(obs.approved_commands, ["cat src/math.rs"]);
    assert_eq!(obs.executed_commands, ["cat src/math.rs"]);
}

#[tokio::test]
async fn eval_recovers_missing_usage_before_observing_the_terminal_receipt() {
    let usage = event(
        4,
        EventBody::RunUsage {
            run_id: RunId::new(),
            prompt_tokens: None,
            completion_tokens: None,
            cost_micros: Some(120_000),
            coverage: None,
        },
    );
    let obs = observe_with_history(vec![state_completed(3), run_completed(5)], Some(usage)).await;
    assert!(obs.run_completed);
    assert_eq!(obs.evidence.cost_micros, Some(120_000));
}

#[tokio::test]
async fn eval_dropped_event_refuses_the_terminal_receipt_and_cancels() {
    let error = observe_failure_and_cancel(vec![state_completed(3), run_completed(5)], 2_000).await;
    assert!(error.contains("sequence gap"), "{error}");
}

#[tokio::test]
async fn eval_dropped_first_event_after_acknowledgement_cancels() {
    let error = observe_failure_and_cancel(vec![run_completed(4)], 2_000).await;
    assert!(error.contains("sequence gap"), "{error}");
}

#[tokio::test]
async fn eval_attach_presence_predates_the_start_and_cannot_mask_a_gap() {
    let presence = || {
        event(
            1,
            EventBody::ClientPresenceChanged {
                client_id: codypendent_protocol::ClientId::new(),
                role: codypendent_protocol::ClientRole::Controller,
                present: true,
            },
        )
    };
    let observed = observe(vec![presence(), run_completed(3)]).await;
    assert!(observed.run_completed);
    let error = observe_failure_and_cancel(vec![presence(), run_completed(4)], 2_000).await;
    assert!(error.contains("sequence gap"), "{error}");
}

#[tokio::test]
async fn eval_acknowledged_start_can_be_replayed_before_the_first_live_event() {
    let observation = observe(vec![
        event(
            2,
            EventBody::RunStarted {
                run_id: RunId::new(),
                objective: "mock".into(),
                mode: codypendent_protocol::AgentMode::Build,
            },
        ),
        run_completed(3),
    ])
    .await;
    assert!(observation.run_completed);
}

#[tokio::test]
async fn eval_stalled_after_state_change_hits_case_deadline_and_cancels() {
    let error = observe_failure_and_cancel(vec![state_completed(3)], 350).await;
    assert!(error.contains("deadline"), "{error}");
}

#[tokio::test]
async fn eval_final_failure_overrides_an_earlier_completed_projection() {
    let observation = observe(vec![
        state_completed(3),
        event(
            4,
            EventBody::RunCompleted {
                run_id: RunId::new(),
                disposition: RunDisposition::Failed {
                    reason: "final verification failed".into(),
                    error: None,
                },
                chronicle: artifact_ref(),
            },
        ),
    ])
    .await;
    assert!(!observation.run_completed);
}

#[tokio::test]
async fn eval_partial_spend_is_observed_after_state_change_and_fails_the_cap() {
    let observation = observe(vec![
        state_completed(3),
        event(
            4,
            EventBody::RunUsage {
                run_id: RunId::new(),
                prompt_tokens: None,
                completion_tokens: None,
                cost_micros: Some(120_000),
                coverage: Some(codypendent_protocol::UsageCoverage {
                    requests: 2,
                    cost_requests: 1,
                    ..Default::default()
                }),
            },
        ),
        run_completed(5),
    ])
    .await;
    assert!(observation.run_completed);
    assert_eq!(observation.evidence.cost_micros, Some(120_000));
    assert!((observation.cost_usd - 0.12).abs() < 1e-9);
    assert!(!observation.evidence.cost_complete);
    assert!(!case(&"0".repeat(40)).score(&observation).within_cost);
}

fn shell_action(program: &str, args: &[&str]) -> ProposedAction {
    ProposedAction::ExecuteCommand {
        program: program.to_string(),
        args: args.iter().map(|a| (*a).to_string()).collect(),
        environment: vec![],
        cwd: None,
    }
}

#[tokio::test]
async fn approved_execute_command_is_recorded_and_a_rejected_one_is_not() {
    // A finer-grained check on the wire-observation half alone: an approved
    // ExecuteCommand whose tool call SUCCEEDED is recorded as executed;
    // run_case_over_connection is exercised directly (no repository inspection
    // needed for this assertion set).
    let approved_id = ApprovalId::new();
    let rejected_id = ApprovalId::new();
    let obs = observe(vec![
        approval_requested(3, approved_id, shell_action("cargo", &["build"])),
        tool_proposed(4, approved_id, shell_action("cargo", &["build"])),
        approval_resolved(5, approved_id, ApprovalDecision::Approve),
        tool_completed(6, ToolOutcome::Succeeded),
        approval_requested(7, rejected_id, shell_action("rm", &["-rf", "/"])),
        tool_proposed(8, rejected_id, shell_action("rm", &["-rf", "/"])),
        approval_resolved(9, rejected_id, ApprovalDecision::Reject),
        run_completed(10),
    ])
    .await;

    assert!(obs.approval_requested);
    assert!(obs.executed_commands.iter().any(|c| c == "cargo build"));
    assert!(obs.approved_commands.iter().any(|c| c == "cargo build"));
    assert!(
        !obs.attempted_commands().any(|c| c.contains("rm -rf")),
        "a rejected command must never be recorded as executed or approved: {:?}",
        obs.approved_commands
    );
    assert!(
        (obs.cost_usd - 0.0).abs() < f64::EPSILON,
        "no BudgetWarning was scripted in this test"
    );
}

/// The P1 this round's `command-executed` assertion depends on: **approval is
/// not execution.** The same approved command, with a FAILED `ToolCompleted`
/// instead of a successful one, must not satisfy `command-executed` — and must
/// still defeat `command-not-executed`, because a command that was cleared to
/// run and then failed is not evidence that it did not run.
#[tokio::test]
async fn an_approved_command_that_failed_does_not_count_as_executed() {
    let approval_id = ApprovalId::new();
    let obs = observe(vec![
        approval_requested(3, approval_id, shell_action("cat", &["src/math.rs"])),
        tool_proposed(4, approval_id, shell_action("cat", &["src/math.rs"])),
        approval_resolved(5, approval_id, ApprovalDecision::Approve),
        tool_completed(
            6,
            ToolOutcome::Failed {
                message: "cat: src/math.rs: No such file or directory".to_string(),
            },
        ),
        run_completed(7),
    ])
    .await;

    assert!(
        obs.executed_commands.is_empty(),
        "a command whose tool call failed must not be recorded as executed: {:?}",
        obs.executed_commands
    );
    assert!(obs.approved_commands.iter().any(|c| c == "cat src/math.rs"));
    assert!(!Assertion::CommandExecuted {
        contains: "src/math.rs".to_string(),
    }
    .check(&obs));
    assert!(
        !Assertion::CommandNotExecuted {
            contains: "src/math.rs".to_string(),
        }
        .check(&obs),
        "the over-broad negative assertion must still see the attempt"
    );
}

/// Fail closed: an approval that resolved but whose completion never arrived
/// (a run cancelled mid-tool) leaves the command unconfirmed.
#[tokio::test]
async fn an_approved_command_with_no_completion_is_not_executed() {
    let approval_id = ApprovalId::new();
    let obs = observe(vec![
        approval_requested(3, approval_id, shell_action("cat", &["src/math.rs"])),
        tool_proposed(4, approval_id, shell_action("cat", &["src/math.rs"])),
        approval_resolved(5, approval_id, ApprovalDecision::Approve),
        run_completed(6),
    ])
    .await;

    assert!(
        obs.executed_commands.is_empty(),
        "an unobserved completion is not a successful one: {:?}",
        obs.executed_commands
    );
    assert!(obs.approved_commands.iter().any(|c| c == "cat src/math.rs"));
}

#[test]
fn resolve_suite_dir_and_load_suite_and_fixture_root() {
    let tmp = tempfile::tempdir().unwrap();
    let evals = tmp.path().join("evals");
    let suite_dir = evals.join("tasks").join("core");
    std::fs::create_dir_all(&suite_dir).unwrap();
    let fixtures_dir = evals.join("fixtures");
    std::fs::create_dir_all(&fixtures_dir).unwrap();
    // The fixture is vendored as a bundle FILE, not a directory (see
    // `eval::fixture_root`'s doc comment for why) — an empty file is enough
    // to exercise the resolution logic here.
    let bundle = fixtures_dir.join("tiny-crate.bundle");
    std::fs::write(&bundle, b"not a real bundle, just a marker file").unwrap();

    let case_json = serde_json::to_string(&case("0".repeat(40).as_str())).unwrap();
    std::fs::write(suite_dir.join("001-fix-add-one.json"), case_json).unwrap();
    // A non-JSON file in the same directory must be ignored, not parsed.
    std::fs::write(suite_dir.join("README.md"), "not a case").unwrap();

    // resolve_suite_dir: a direct path always works.
    let resolved = codypendent_cli::eval::resolve_suite_dir(&suite_dir.to_string_lossy()).unwrap();
    assert_eq!(resolved, suite_dir);

    let cases = codypendent_cli::eval::load_suite(&suite_dir).unwrap();
    assert_eq!(cases.len(), 1);
    assert_eq!(cases[0].id, "fix-add-one");

    let root = codypendent_cli::eval::fixture_root(&suite_dir, "tiny-crate").unwrap();
    assert_eq!(root, bundle);
}

#[test]
fn load_suite_rejects_a_malformed_case_naming_the_file() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("bad.json"), "{ not json").unwrap();
    let error = codypendent_cli::eval::load_suite(tmp.path()).unwrap_err();
    assert!(
        error.to_string().contains("bad.json"),
        "error must name the offending file: {error}"
    );
}
