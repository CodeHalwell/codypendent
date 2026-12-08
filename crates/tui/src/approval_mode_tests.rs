use crate::{
    accessible_snapshot, map_accessible_input, reduce, Action, AppState, ApprovalMode, Intent,
};

fn choose(state: &mut AppState, command: &str) {
    reduce(state, Action::OpenPalette);
    reduce(state, Action::InputPaste(command.into()));
    reduce(state, Action::InputSubmit);
}

#[test]
fn approval_commands_queue_only_settings_and_preserve_the_draft_and_run_mode() {
    for (command, mode) in [("auto", ApprovalMode::Auto), ("ask", ApprovalMode::Ask)] {
        let mut state = AppState::new();
        state.composer = "unfinished objective".into();
        state.composer_cursor = state.composer.len();
        state.default_mode = codypendent_protocol::AgentMode::Review;
        state.pending_model = Some(codypendent_protocol::ModelId("chosen-model".into()));
        choose(&mut state, command);
        assert_eq!(state.drain_outbox(), vec![Intent::SetApprovalMode { mode }]);
        assert_eq!(state.approval_mode, None);
        assert_eq!(state.composer, "unfinished objective");
        assert_eq!(state.default_mode, codypendent_protocol::AgentMode::Review);
        assert_eq!(state.pending_model.as_ref().unwrap().0, "chosen-model");
    }
}

#[test]
fn accessible_palette_can_choose_ask_and_announces_effective_new_run_mode() {
    let mut state = AppState::new();
    for line in ["/", "type ask", "enter"] {
        for action in map_accessible_input(line, state.input_mode()) {
            reduce(&mut state, action);
        }
    }
    assert_eq!(
        state.drain_outbox(),
        vec![Intent::SetApprovalMode {
            mode: ApprovalMode::Ask
        }]
    );
    reduce(
        &mut state,
        Action::ApprovalModeLoaded {
            result: Ok(ApprovalMode::Ask),
            requested: Some(ApprovalMode::Auto),
        },
    );
    let text = accessible_snapshot(&state);
    assert!(text.contains("New-run approvals: Ask. Controls: /auto or /ask."));
    assert!(text.contains("repository requires Ask"));
    let backend = ratatui::backend::TestBackend::new(120, 35);
    let mut terminal = ratatui::Terminal::new(backend).unwrap();
    terminal
        .draw(|frame| crate::render(frame, &state, &crate::Theme::dark()))
        .unwrap();
    let rendered = terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|cell| cell.symbol())
        .collect::<String>();
    assert!(rendered.contains("new approvals:Ask"));
}

#[test]
fn a_pending_update_cannot_queue_a_conflicting_write() {
    let mut state = AppState::new();
    state.approval_mode = Some(ApprovalMode::Auto);
    reduce(&mut state, Action::ApprovalModeLoading);
    choose(&mut state, "ask");
    assert!(state.drain_outbox().is_empty());
    assert_eq!(state.approval_mode, Some(ApprovalMode::Auto));
    assert_eq!(state.approval_mode_label(), "updating");
    assert!(state.notice.unwrap().0.contains("try again"));
}

#[test]
fn advertised_accessible_aliases_change_settings_without_submitting_a_run() {
    for (command, mode) in [("/auto", ApprovalMode::Auto), ("/ask", ApprovalMode::Ask)] {
        let mut state = AppState::new();
        state.composer = "keep this draft".into();
        state.composer_cursor = state.composer.len();
        for action in map_accessible_input(command, state.input_mode()) {
            reduce(&mut state, action);
        }
        assert_eq!(state.drain_outbox(), vec![Intent::SetApprovalMode { mode }]);
        assert_eq!(state.composer, "keep this draft");
        assert!(state.runs.is_empty());
    }
}

#[test]
fn approval_aliases_inside_an_overlay_stay_plain_text() {
    use crate::Overlay;
    for command in ["/auto", "/ask"] {
        let mut state = AppState::new();
        state.overlay = Overlay::SessionRename {
            session_id: codypendent_protocol::SessionId::new(),
            buffer: "typed title".into(),
            cursor: 5,
            selected: 0,
        };
        for action in map_accessible_input(command, state.input_mode()) {
            reduce(&mut state, action);
        }
        assert!(
            state.drain_outbox().is_empty(),
            "`{command}` must not write settings while a rename dialog is open"
        );
        let Overlay::SessionRename { buffer, .. } = &state.overlay else {
            panic!(
                "`{command}` replaced the rename dialog: {:?}",
                state.overlay
            );
        };
        assert!(
            buffer.contains(command),
            "the alias is ordinary text inside the editor: {buffer:?}"
        );
    }
}

#[test]
fn failed_settings_never_claim_auto_or_decide_pending_approvals() {
    let mut state = AppState::new();
    state.pending_approvals.push(crate::PendingApproval {
        approval_id: codypendent_protocol::ApprovalId::new(),
        action: codypendent_protocol::ProposedAction::ReadFiles {
            paths: vec!["fixture/file".into()],
        },
        risk: codypendent_protocol::Risk {
            level: codypendent_protocol::RiskLevel::Low,
            reasons: vec![],
        },
        run_id: None,
        pattern: None,
    });
    reduce(&mut state, Action::ApprovalModeLoading);
    reduce(
        &mut state,
        Action::ApprovalModeLoaded {
            result: Err("malformed policy".into()),
            requested: Some(ApprovalMode::Auto),
        },
    );
    assert_eq!(state.approval_mode, None);
    assert_eq!(state.approval_mode_label(), "unavailable");
    assert!(!state.approval_mode_pending);
    assert_eq!(state.pending_approvals.len(), 1);
    assert!(state.drain_outbox().is_empty());
    assert!(accessible_snapshot(&state).contains("approval settings unavailable: malformed policy"));
}
