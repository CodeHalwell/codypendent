use codypendent_protocol::{
    Actor, AgentId, AgentMode, EventBody, ModelId, RunDisposition, RunId, SessionEvent,
};
use codypendent_tui::{reduce, Action, AppState, Intent, Theme};
use ratatui::{backend::TestBackend, Terminal};

fn event(state: &mut AppState, actor: Actor, body: EventBody) {
    reduce(
        state,
        Action::daemon_event(SessionEvent {
            sequence: 1,
            occurred_at: "2026-11-08T12:00:00Z".parse().unwrap(),
            causation_id: None,
            correlation_id: None,
            actor,
            body,
        }),
    );
}

fn actor(run_id: RunId, model: &str) -> Actor {
    Actor::Agent {
        agent_id: AgentId::new(),
        run_id,
        model: ModelId(model.into()),
    }
}

fn started(state: &mut AppState) -> RunId {
    let run_id = RunId::new();
    event(
        state,
        Actor::System,
        EventBody::RunStarted {
            run_id,
            objective: "Review the change".into(),
            mode: AgentMode::Build,
        },
    );
    run_id
}

fn delta(state: &mut AppState, run_id: RunId, model: &str, text: &str, thought: bool) {
    event(
        state,
        actor(run_id, model),
        EventBody::ModelStreamDelta {
            run_id,
            text: text.into(),
            thought,
        },
    );
}

fn screen(state: &AppState) -> String {
    let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
    terminal
        .draw(|frame| codypendent_tui::render(frame, state, &Theme::dark()))
        .unwrap();
    terminal
        .backend()
        .buffer()
        .content
        .chunks(120)
        .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn replies_keep_the_same_plain_margin_when_markdown_finishes() {
    let mut state = AppState::new();
    let run_id = started(&mut state);
    delta(
        &mut state,
        run_id,
        "provider/test",
        "Begin here.\n\n```python\nprint(42)\n```\n\nEnd here.",
        false,
    );
    let streaming = screen(&state);
    event(
        &mut state,
        Actor::System,
        EventBody::RunStateChanged {
            run_id,
            state: codypendent_protocol::RunState::Completed,
        },
    );
    for output in [streaming, screen(&state)] {
        let margin = |label: &str| {
            let row = output.lines().find(|row| row.contains(label)).unwrap();
            row.split_once(label).unwrap().0
        };
        let indent = margin("codypendent · provider/test");
        assert!(indent.trim().is_empty(), "{output}");
        for text in ["Begin here.", "print(42)", "End here."] {
            assert_eq!(margin(text), indent, "{output}");
        }
        assert!(!output.contains(['▎', '▌', '⏺']), "{output}");
    }
}

#[test]
fn run_telemetry_model_is_not_blanked_by_an_empty_actor_model() {
    use codypendent_protocol::ToolOutcome;
    let mut state = AppState::new();
    let run_id = started(&mut state);
    delta(
        &mut state,
        run_id,
        "provider/actual",
        "First response.",
        false,
    );
    assert!(screen(&state).contains("provider/actual"));
    event(
        &mut state,
        actor(run_id, ""),
        EventBody::ToolStarted {
            run_id,
            tool: "shell.run".into(),
            args_digest: "fixture".into(),
            label: None,
        },
    );
    event(
        &mut state,
        actor(run_id, ""),
        EventBody::ToolCompleted {
            run_id,
            tool: "shell.run".into(),
            outcome: ToolOutcome::Succeeded,
            artifact: None,
        },
    );
    let output = screen(&state);
    assert!(
        output.contains("provider/actual"),
        "an empty actor model blanked the run model:\n{output}"
    );
    assert!(!output.contains("model none"), "{output}");
}

#[test]
fn response_labels_survive_tools_completion_and_picker_changes() {
    let mut state = AppState::new();
    let run_id = started(&mut state);
    delta(
        &mut state,
        run_id,
        "provider/actual-A",
        "First response.",
        false,
    );
    event(
        &mut state,
        actor(run_id, "configured-route"),
        EventBody::ToolStarted {
            run_id,
            tool: "workspace.read_file".into(),
            args_digest: "fixture".into(),
            label: None,
        },
    );
    delta(
        &mut state,
        run_id,
        "provider/actual-B",
        "Second response.",
        false,
    );
    event(
        &mut state,
        actor(run_id, "configured-route"),
        EventBody::RunCompleted {
            run_id,
            disposition: RunDisposition::Completed { summary: None },
            chronicle: codypendent_protocol::ArtifactRef {
                id: codypendent_protocol::ArtifactId::new(),
                media_type: "application/json".into(),
                byte_length: 0,
                sha256: "0".repeat(64),
                sensitivity: codypendent_protocol::DataClassification::Internal,
            },
        },
    );
    state.pending_model = Some(ModelId("new-picker-choice".into()));
    let output = screen(&state);
    let headers: Vec<_> = output
        .lines()
        .filter(|line| line.trim_start().starts_with("codypendent"))
        .collect();
    assert!(
        headers
            .iter()
            .any(|line| line.contains("provider/actual-A")),
        "{output}"
    );
    assert!(
        headers
            .iter()
            .any(|line| line.contains("provider/actual-B")),
        "{output}"
    );
    assert!(
        headers
            .iter()
            .all(|line| !line.contains("configured-route") && !line.contains("new-picker-choice")),
        "{output}"
    );
}

#[test]
fn unknown_response_does_not_inherit_a_previous_response_model() {
    for known_response in [false, true] {
        let mut state = AppState::new();
        let run_id = started(&mut state);
        if known_response {
            delta(
                &mut state,
                run_id,
                "provider/actual",
                "Known response.",
                false,
            );
        }
        event(
            &mut state,
            actor(run_id, "configured-route"),
            EventBody::ToolStarted {
                run_id,
                tool: "workspace.read_file".into(),
                args_digest: "fixture".into(),
                label: None,
            },
        );
        delta(&mut state, run_id, "", "Unreported response.", false);
        let output = screen(&state);
        let headers: Vec<_> = output
            .lines()
            .filter(|line| line.trim_start().starts_with("codypendent"))
            .collect();
        assert_eq!(headers.len(), 2, "{output}");
        assert_eq!(
            headers[0].contains("provider/actual"),
            known_response,
            "{output}"
        );
        assert!(headers[1].contains("model unreported"), "{output}");
        assert!(
            !headers[1].contains("provider/actual") && !headers[1].contains("configured-route"),
            "{output}"
        );
    }
}

#[test]
fn reasoning_chunks_keep_their_response_identity_and_accessible_labels() {
    let mut state = AppState::new();
    let run_id = started(&mut state);
    delta(
        &mut state,
        run_id,
        "provider/thinking",
        "First thought. ",
        true,
    );
    delta(
        &mut state,
        run_id,
        "provider/thinking",
        "Continued thought.",
        true,
    );
    delta(&mut state, run_id, "", "Unreported thought.", true);
    let thoughts: Vec<_> = state.runs[0]
        .transcript
        .iter()
        .filter_map(|entry| {
            if let codypendent_tui::TranscriptEntry::Reasoning { text, .. } = entry {
                Some(text.as_str())
            } else {
                None
            }
        })
        .collect();
    assert_eq!(
        thoughts,
        ["First thought. Continued thought.", "Unreported thought."]
    );
    let accessible = codypendent_tui::accessible_snapshot(&state);
    assert!(
        accessible.contains("Response model: provider/thinking"),
        "{accessible}"
    );
    assert!(
        accessible.contains("Response model: unreported"),
        "{accessible}"
    );
    let output = screen(&state);
    let headers: Vec<_> = output
        .lines()
        .filter(|line| line.trim_start().starts_with("codypendent"))
        .collect();
    assert_eq!(headers.len(), 2, "{output}");
    assert!(headers[0].contains("provider/thinking"), "{output}");
    assert!(!headers[1].contains("provider/thinking"), "{output}");
    assert!(headers[1].contains("model unreported"), "{output}");
}

#[test]
fn a_large_second_draft_keeps_its_payload_while_the_first_run_starts() {
    let mut state = AppState::new();
    reduce(&mut state, Action::InputPaste("first objective".into()));
    reduce(&mut state, Action::InputSubmit);
    state.drain_outbox();
    let pasted = "one\ntwo\nthree\nfour\nfive\nsix";
    reduce(&mut state, Action::InputPaste(pasted.into()));
    let displayed = state.composer.clone();
    for _ in 0..2 {
        reduce(&mut state, Action::InputSubmit);
        assert!(state.outbox.is_empty());
        assert_eq!(state.composer, displayed);
    }
    started(&mut state);
    reduce(&mut state, Action::InputSubmit);
    assert!(
        matches!(state.drain_outbox().as_slice(), [Intent::QueuePrompt { text, .. }] if text == pasted)
    );
    assert!(state.composer.is_empty());
    assert!(state.pasted_blocks.is_empty());
}
