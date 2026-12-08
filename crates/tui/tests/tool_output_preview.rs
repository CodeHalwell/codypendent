use codypendent_protocol::{
    Actor, AgentMode, ArtifactId, ArtifactRef, DataClassification, EventBody, RunId, SessionEvent,
    ToolOutcome,
};
use codypendent_tui::{reduce, Action, AppState};

fn event(state: &mut AppState, body: EventBody) {
    reduce(
        state,
        Action::daemon_event(SessionEvent {
            sequence: 1,
            occurred_at: "2026-11-08T12:00:00Z".parse().unwrap(),
            causation_id: None,
            correlation_id: None,
            actor: Actor::System,
            body,
        }),
    );
}

fn fixture() -> (AppState, RunId, ArtifactRef) {
    let mut state = AppState::new();
    let run = RunId::new();
    let artifact = ArtifactRef {
        id: ArtifactId::new(),
        media_type: "text/plain".into(),
        byte_length: 50_000,
        sha256: "1".repeat(64),
        sensitivity: DataClassification::Internal,
    };
    event(
        &mut state,
        EventBody::RunStarted {
            run_id: run,
            objective: "Inspect stored output".into(),
            mode: AgentMode::Build,
        },
    );
    event(
        &mut state,
        EventBody::ToolStarted {
            run_id: run,
            tool: "workspace.read_file".into(),
            args_digest: "fixture".into(),
            label: Some("README.md".into()),
        },
    );
    event(
        &mut state,
        EventBody::ToolCompleted {
            run_id: run,
            tool: "workspace.read_file".into(),
            outcome: ToolOutcome::Succeeded,
            artifact: Some(artifact.clone()),
        },
    );
    state.runs[0].transcript_selected = 1;
    (state, run, artifact)
}

#[test]
fn only_an_explicit_expand_reads_completed_text_output() {
    let (mut state, _, _) = fixture();
    assert!(
        state.drain_outbox().is_empty(),
        "replay must never fetch output"
    );
    reduce(&mut state, Action::Expand);
    assert_eq!(
        state.drain_outbox().len(),
        1,
        "explicit expansion requests one bounded preview"
    );
    reduce(&mut state, Action::Expand);
    reduce(&mut state, Action::Expand);
    assert!(
        state.drain_outbox().is_empty(),
        "a pending preview must not be requested twice"
    );
}

fn request(state: &mut AppState) -> (RunId, ArtifactRef, u64) {
    let intents = state.drain_outbox();
    let [codypendent_tui::Intent::LoadToolOutputPreview {
        run_id,
        artifact,
        request_id,
    }] = intents.as_slice()
    else {
        panic!("expected one preview request, got {intents:?}");
    };
    (*run_id, artifact.clone(), *request_id)
}

fn deliver(
    state: &mut AppState,
    request: &(RunId, ArtifactRef, u64),
    result: Result<codypendent_tui::state::ToolOutputPreviewData, String>,
) {
    reduce(
        state,
        Action::ToolOutputPreviewReceived {
            run_id: request.0,
            artifact: request.1.clone(),
            request_id: request.2,
            result,
        },
    );
}

fn preview(state: &AppState) -> &Option<codypendent_tui::state::ToolOutputPreview> {
    let codypendent_tui::state::TranscriptEntry::Tool(card) = &state.runs[0].transcript[1] else {
        panic!("tool card missing")
    };
    &card.output_preview
}

fn ready(
    text: &str,
    truncated: bool,
) -> Result<codypendent_tui::state::ToolOutputPreviewData, String> {
    Ok(codypendent_tui::state::ToolOutputPreviewData {
        text: text.into(),
        truncated,
    })
}

#[test]
fn errors_can_retry_and_reconnect_drops_old_responses_without_reading() {
    use codypendent_tui::state::ToolOutputPreview;
    let (mut state, _, _) = fixture();
    reduce(&mut state, Action::Expand);
    let first = request(&mut state);
    deliver(&mut state, &first, Err("connection failed".into()));
    assert!(
        matches!(preview(&state), Some(ToolOutputPreview::Failed(message)) if message == "connection failed")
    );
    reduce(&mut state, Action::Expand);
    reduce(&mut state, Action::Expand);
    let second = request(&mut state);
    assert_ne!(first.2, second.2);
    deliver(&mut state, &first, ready("stale first request", false));
    assert!(
        matches!(preview(&state), Some(ToolOutputPreview::Loading { request_id }) if *request_id == second.2)
    );
    reduce(&mut state, Action::ResetToolOutputPreviews);
    deliver(&mut state, &second, ready("stale connection", false));
    assert!(preview(&state).is_none());
    assert!(state.drain_outbox().is_empty());
    reduce(&mut state, Action::Expand);
    reduce(&mut state, Action::Expand);
    let third = request(&mut state);
    deliver(&mut state, &third, ready("fresh output", false));
    assert!(
        matches!(preview(&state), Some(ToolOutputPreview::Ready(data)) if data.text == "fresh output")
    );
}

#[test]
fn responses_are_bound_to_the_exact_run_artifact_and_request() {
    use codypendent_tui::state::ToolOutputPreview;
    let (mut state, _, _) = fixture();
    reduce(&mut state, Action::Expand);
    let original = request(&mut state);
    let mut wrong = original.clone();
    wrong.0 = RunId::new();
    deliver(&mut state, &wrong, ready("wrong run", false));
    wrong = original.clone();
    wrong.1.sha256 = "2".repeat(64);
    deliver(&mut state, &wrong, ready("wrong artifact revision", false));
    wrong = original.clone();
    wrong.2 += 1;
    deliver(&mut state, &wrong, ready("wrong request", false));
    assert!(matches!(
        preview(&state),
        Some(ToolOutputPreview::Loading { .. })
    ));
    assert!(codypendent_tui::state::pending_tool_output_preview(
        &state,
        original.0,
        &original.1,
        original.2
    ));
    state.begin_new_session();
    assert!(!codypendent_tui::state::pending_tool_output_preview(
        &state,
        original.0,
        &original.1,
        original.2
    ));
    deliver(&mut state, &original, ready("previous chat", false));
    assert!(state.runs.is_empty());
    assert!(state.drain_outbox().is_empty());
}

#[test]
fn binary_and_running_tools_never_request_previews() {
    use codypendent_tui::state::{ToolStatus, TranscriptEntry};
    for running in [false, true] {
        let (mut state, _, _) = fixture();
        let TranscriptEntry::Tool(card) = &mut state.runs[0].transcript[1] else {
            panic!("tool missing")
        };
        if running {
            card.status = ToolStatus::Running;
        } else {
            card.artifact.as_mut().unwrap().media_type = "image/png".into();
        }
        reduce(&mut state, Action::Expand);
        assert!(state.drain_outbox().is_empty());
        assert!(preview(&state).is_none());
    }
}

#[test]
fn previews_are_literal_terminal_safe_bounded_and_mark_omissions() {
    use codypendent_tui::state::{ToolOutputPreview, MAX_TOOL_OUTPUT_PREVIEW_BYTES};
    use ratatui::{backend::TestBackend, Terminal};
    let (mut state, _, _) = fixture();
    reduce(&mut state, Action::Expand);
    let pending = request(&mut state);
    let text = format!("\u{1b}]0;hijack\u{7}<script>literal</script>\nline two\nline three\nline four\nline five\n{}", "界\t".repeat(10_000));
    deliver(&mut state, &pending, ready(&text, true));
    let Some(ToolOutputPreview::Ready(data)) = preview(&state) else {
        panic!("preview missing")
    };
    assert!(data.text.len() <= MAX_TOOL_OUTPUT_PREVIEW_BYTES);
    assert!(!data.text.contains('\u{1b}') && !data.text.contains("hijack"));
    let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
    terminal
        .draw(|frame| codypendent_tui::render(frame, &state, &codypendent_tui::Theme::dark()))
        .unwrap();
    let screen = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<String>();
    assert!(screen.contains("Stored output preview"));
    assert!(screen.contains("First 16 KiB only"));
    assert!(screen.contains("<script>literal</script>"));
    assert!(screen.contains("lines omitted"));
    assert!(!screen.contains("line five"));
}

#[test]
fn newly_exposed_read_tools_reconcile_denial_and_completion_into_one_card() {
    use codypendent_protocol::ProposedAction;
    use codypendent_tui::state::TranscriptEntry;
    for tool in ["workspace.list_directory", "artifact.read"] {
        let (mut state, run, _) = fixture();
        event(
            &mut state,
            EventBody::ToolDenied {
                run_id: run,
                action: ProposedAction::ReadFiles { paths: vec![] },
                reasons: vec!["scope refused".into()],
            },
        );
        event(
            &mut state,
            EventBody::ToolCompleted {
                run_id: run,
                tool: tool.into(),
                outcome: ToolOutcome::Failed {
                    message: "scope refused".into(),
                },
                artifact: None,
            },
        );
        let cards = state.runs[0]
            .transcript
            .iter()
            .filter_map(|entry| match entry {
                TranscriptEntry::Tool(card) => Some(card),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(cards.len(), 2, "one existing card and one refused call");
        assert_eq!(cards[1].tool, tool);
        assert!(matches!(cards[1].outcome, Some(ToolOutcome::Failed { .. })));
    }
}
