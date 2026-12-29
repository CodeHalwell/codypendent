use super::*;

fn activity_state() -> AppState {
    let mut s = state_with_tool_and_patch();
    let run = &mut s.runs[0];
    let TranscriptEntry::Tool(card) = &mut run.transcript[1] else {
        unreachable!()
    };
    card.status = ToolStatus::Completed;
    card.outcome = Some(ToolOutcome::Succeeded);
    card.tool = "acp:123".into();
    card.label = Some("Read File · /long/worktree/path/src/logic.py".into());
    let mut second = card.clone();
    second.tool = "acp:456".into();
    second.label = Some("Terminal · /bin/zsh -lc cargo test".into());
    run.transcript.insert(2, TranscriptEntry::Tool(second));
    s
}

#[test]
fn workbench_folds_successes_and_keeps_nested_details_and_patch_accessible() {
    let mut s = activity_state();
    assert_eq!(s.run_layout, RunLayout::Workbench);
    let closed = render_to_string(&s, 120, 32);
    assert!(
        closed.contains("CHANGES") && closed.contains("1 read  ·  1 command"),
        "{closed}"
    );
    let click = Action::ActivateActivity { run: 0, entry: 1 };
    assert!(s
        .hit_map
        .borrow()
        .iter()
        .any(|(_, action)| *action == click));
    assert!(!s.hit_map.borrow().iter().any(|(_, action)| matches!(
        action,
        Action::ActivateFold {
            run: 0,
            entry: 1 | 2
        }
    )));
    reduce(&mut s, click);
    assert!(s.runs[0].groups.on_header);
    let opened = render_to_string(&s, 120, 32);
    assert!(
        opened
            .lines()
            .any(|l| transcript_column(l).contains("src/logic.py"))
            && !opened.contains("/long/worktree"),
        "{opened}"
    );
    reduce(&mut s, Action::BrowseFoldNext);
    assert!(!s.runs[0].groups.on_header);
    reduce(&mut s, Action::Expand);
    let detail = render_to_string(&s, 120, 32);
    assert!(
        detail.contains("/long/worktree/path/src/logic.py"),
        "{detail}"
    );
    reduce(&mut s, Action::BrowseFoldPrev);
    reduce(&mut s, Action::Expand);
    assert!(s.runs[0].groups.open.is_empty());
    reduce(&mut s, Action::BrowseFoldNext);
    assert_eq!(s.runs[0].transcript_selected, 3);
    reduce(&mut s, Action::Expand);
    let diff = render_to_string(&s, 120, 32);
    assert!(
        diff.contains("+new") && diff.contains("-old") && !diff.contains("long/worktree"),
        "{diff}"
    );
    reduce(&mut s, Action::Expand);
    assert!(!render_to_string(&s, 120, 32).contains("+new"));
}

#[test]
fn waiting_unknown_and_failed_tools_stay_outside_activity_groups() {
    let mut s = activity_state();
    let TranscriptEntry::Tool(card) = &s.runs[0].transcript[1] else {
        unreachable!()
    };
    let mut tool = card.clone();
    for (status, outcome) in [
        (ToolStatus::Running, None),
        (ToolStatus::Proposed, None),
        (ToolStatus::Completed, None),
        (
            ToolStatus::Completed,
            Some(ToolOutcome::Failed {
                message: "exit 1".into(),
            }),
        ),
    ] {
        tool.status = status;
        tool.outcome = outcome;
        tool.label = Some("Search · IMPORTANT".into());
        s.runs[0]
            .transcript
            .insert(3, TranscriptEntry::Tool(tool.clone()));
        let screen = render_to_string(&s, 80, 25);
        assert!(
            screen.contains("IMPORTANT") && screen.contains("1 read"),
            "{screen}"
        );
        assert!(s
            .hit_map
            .borrow()
            .iter()
            .any(|(_, action)| *action == Action::ActivateFold { run: 0, entry: 3 }));
        s.runs[0].transcript.remove(3);
    }
}

#[test]
fn layout_switches_reproject_the_same_run_even_at_the_same_width() {
    let mut s = activity_state();
    let mut bodies = std::collections::HashSet::new();
    for view in RunLayout::ALL {
        s.run_layout = view;
        let screen = render_to_string(&s, 120, 34);
        assert!(
            screen.contains("ship it") && screen.contains("src/lib.rs"),
            "{view:?}\n{screen}"
        );
        assert_eq!(
            screen.contains("1 read  ·  1 command"),
            view != RunLayout::Console,
            "{screen}"
        );
        assert_eq!(
            screen.contains("+new"),
            matches!(view, RunLayout::Patch | RunLayout::Studio),
            "{screen}"
        );
        assert_eq!(
            screen.contains("CHANGES"),
            matches!(view, RunLayout::Workbench | RunLayout::Studio),
            "{screen}"
        );
        assert!(
            bodies.insert(screen.lines().skip(1).collect::<Vec<_>>().join("\n")),
            "{view:?} duplicated a previous screen"
        );
        for (w, h) in [(0, 0), (1, 2), (36, 9), (80, 24), (92, 18), (120, 34)] {
            let _ = render_buffer(&s, w, h, &Theme::light());
        }
    }
    s.run_layout = RunLayout::Workbench;
    s.transcript_browse = true;
    s.runs[0].transcript_selected = 2;
    let screen = render_to_string(&s, 80, 25);
    assert!(
        screen.contains("cargo test") && screen.contains("▾  Activity"),
        "a search result must open its group\n{screen}"
    );
}

#[test]
fn run_paths_keep_the_file_and_acp_updates_keep_the_edit_verb() {
    let s = activity_state();
    let TranscriptEntry::Tool(mut tool) = s.runs[0].transcript[1].clone() else {
        unreachable!()
    };
    let path = "/private/tmp/example/run-14aef6398f32/test_route.py";
    tool.label = Some(format!("Edit File · {path}"));
    assert_eq!(
        activity::compact_tool(&tool, 30),
        "Edit File · test_route.py"
    );
    assert_eq!(
        activity::updated_label(&tool, format!("Tool · {path}")),
        format!("Edit File · {path}")
    );
    assert_eq!(
        activity::updated_label(&tool, "Tool · other".into()),
        "Tool · other"
    );
    tool.label = Some(format!("Tool · {path}"));
    assert_eq!(activity::compact_tool(&tool, 30), "Tool · test_route.py");
}

#[test]
fn recovery_notice_keeps_the_only_copy_warning_and_reveals_the_full_path() {
    for (message, expected) in [
        ("Its diff is saved as artifact abc.", "diff saved"),
        (
            "No patch could be exported, so the worktree is the only copy.",
            "only copy · no patch saved",
        ),
    ] {
        let mut state = activity_state();
        state.runs[0].transcript.push(TranscriptEntry::Note {
            text:format!("Kept the worktree /tmp/keep-this-path and its branch `test`: it held uncommitted changes, so nothing was deleted. {message} Recover or discard it with the instructions here."),
            expanded:false,
        });
        let folded = render_to_string(&state, 128, 34);
        assert!(
            folded.contains(expected) && !folded.contains("keep-this-path"),
            "{folded}"
        );
        reduce(&mut state, Action::BrowseFoldPrev);
        reduce(&mut state, Action::Expand);
        assert!(render_to_string(&state, 128, 34).contains("keep-this-path"));
    }
}

fn finished_studio() -> AppState {
    let mut state = activity_state();
    state.run_layout = RunLayout::Studio;
    state.approval_mode = Some(crate::state::ApprovalMode::Auto);
    let run = &mut state.runs[0];
    run.state = RunState::Completed;
    run.model = Some(codypendent_protocol::ModelId(
        "acp/codex-acp#gpt-6.2-sol".into(),
    ));
    let patch = run.transcript.pop().unwrap();
    let TranscriptEntry::Tool(tool) = run.transcript[2].clone() else {
        unreachable!()
    };
    let response = |text: &str| TranscriptEntry::Model {
        text: text.into(),
        rendered: None,
        model: None,
    };
    run.transcript
        .push(response("Retrying with the right fixture."));
    let mut check = tool.clone();
    check.label = Some(
        "Terminal · uv run --offline --isolated --with pytest pytest tests/test_router.py".into(),
    );
    check.outcome = Some(ToolOutcome::Failed {
        message: "exit 1".into(),
    });
    run.transcript.push(TranscriptEntry::Tool(check.clone()));
    check.outcome = Some(ToolOutcome::Succeeded);
    run.transcript.push(TranscriptEntry::Tool(check));
    let mut unknown = tool;
    unknown.label = Some("Terminal · git status".into());
    unknown.outcome = None;
    run.transcript.push(TranscriptEntry::Tool(unknown));
    run.transcript.push(response(
        "Fixed the router and added a regression test.\nThe retry passed.",
    ));
    run.transcript.push(patch);
    run.transcript.push(TranscriptEntry::Completed {
        disposition: RunDisposition::Completed { summary: None },
        expanded: false,
    });
    run.transcript.push(TranscriptEntry::Note {
        text: "Worktree retained for recovery".into(),
        expanded: false,
    });
    state
}

#[test]
fn studio_keeps_the_answer_and_outcomes_visible_and_expands_the_log_and_diff() {
    let mut s = finished_studio();
    for theme in [Theme::light(), Theme::dark()] {
        for (w, h) in [(80, 24), (100, 28), (140, 36), (214, 59)] {
            let text = buffer_text(&render_buffer(&s, w, h, &theme));
            for label in [
                "Work log",
                "5 actions",
                "1 failed",
                "1 unknown",
                "Result",
                "Fixed the router",
                "Worktree retained for recovery",
                "Review diff",
                "src/lib.rs",
            ] {
                assert!(text.contains(label), "missing {label} at {w}x{h}\n{text}");
            }
            assert!(
                !text.contains("Retrying with")
                    && !text.contains("+new")
                    && !text.contains("uv run"),
                "{text}"
            );
            if w >= 100 {
                for label in [
                    "GPT-6.2 Sol",
                    "CHECKS",
                    "3 commands",
                    "2 succeeded",
                    "Run pytest",
                ] {
                    assert!(text.contains(label), "missing {label}\n{text}");
                }
            }
        }
    }
    let click = Action::ActivateActivity { run: 0, entry: 1 };
    assert!(s
        .hit_map
        .borrow()
        .iter()
        .any(|(_, action)| *action == click));
    reduce(&mut s, click);
    let text = render_to_string(&s, 140, 36);
    assert!(
        text.contains("Retrying with") && text.contains("▾  Work log"),
        "{text}"
    );
    reduce(&mut s, Action::Expand);
    reduce(&mut s, Action::BrowseFoldNext);
    reduce(&mut s, Action::Expand);
    let text = render_to_string(&s, 140, 36);
    assert!(
        text.contains("+new") && !text.contains("Retrying with"),
        "{text}"
    );
}

#[test]
fn recap_preserves_selected_tools_and_never_swallows_pending_or_failed_runs() {
    let mut s = finished_studio();
    s.transcript_browse = true;
    s.runs[0].transcript_selected = 4;
    let text = render_to_string(&s, 130, 34);
    assert!(
        text.contains("Retrying with") && text.contains("▾  Work log"),
        "{text}"
    );
    s.transcript_browse = false;
    s.runs[0].state = RunState::Failed;
    let text = render_to_string(&s, 130, 34);
    assert!(
        text.contains("Retrying with") && !text.contains("Work log"),
        "{text}"
    );
    s.runs[0].state = RunState::Completed;
    let TranscriptEntry::Tool(tool) = &mut s.runs[0].transcript[5] else {
        unreachable!()
    };
    tool.status = ToolStatus::Proposed;
    assert!(activity::recap(&s.runs[0], RunLayout::Studio).is_none());
}

#[test]
fn studio_footer_keeps_permissions_and_measured_context_with_keyboard_hints() {
    let mut s = finished_studio();
    let screen = render_to_string(&s, 154, 34);
    let footer = screen.lines().last().unwrap();
    for label in [
        "full access",
        "Auto approvals",
        "Alt-↑/↓ browse",
        "Alt-Enter toggle",
    ] {
        assert!(footer.contains(label), "{label} missing from {footer}");
    }
    assert!(!footer.contains("ctx ─") && !footer.contains("health connected"));
    s.runs[0].context_percent = Some(35);
    assert!(render_to_string(&s, 154, 34).contains("35% context"));
}

#[test]
fn hosted_receipt_keeps_the_full_reason_on_demand_and_warnings_inline() {
    let message = "Hosted Auto selected `acp/codex-acp#gpt-6.2-sol` for focused lookup (primary subscription tier, feedback score +0).";
    let mut s = finished_studio();
    s.runs[0].transcript.insert(
        1,
        TranscriptEntry::Note {
            text: message.into(),
            expanded: false,
        },
    );
    let text = render_to_string(&s, 150, 38);
    assert!(
        text.contains("Primary tier")
            && text.contains("Routing details")
            && !text.contains("feedback score"),
        "{text}"
    );
    reduce(&mut s, Action::ActivateFold { run: 0, entry: 1 });
    assert!(render_to_string(&s, 150, 38).contains("feedback score +0"));
    assert!(activity::subscription_receipt(&format!("{message} Skipped Copilot.")).is_none());
}

#[test]
fn studio_work_log_hit_tracks_the_inset_after_scrolling() {
    let mut s = finished_studio();
    s.runs[0].transcript[0] = TranscriptEntry::User {
        text: "Long prompt\n".repeat(45),
    };
    for height in [24, 38] {
        let screen = render_to_string(&s, 120, height);
        let row = screen
            .lines()
            .position(|line| line.contains("Work log"))
            .unwrap();
        assert!(s.transcript_max_scroll.get() > 0);
        assert!(
            s.hit_map.borrow().iter().any(|(rect, action)| {
                usize::from(rect.y) == row
                    && *action == Action::ActivateActivity { run: 0, entry: 1 }
            }),
            "{screen}"
        );
    }
}

#[test]
fn studio_shell_snippet_has_a_separate_label_and_a_continuous_panel() {
    let mut state = finished_studio();
    let answer = state.runs[0]
        .transcript
        .iter_mut()
        .rev()
        .find(|entry| matches!(entry, TranscriptEntry::Model { .. }))
        .unwrap();
    let text = "Try it locally.\n\n```bash\nuv run adapt tui result.json \\\n  --checkpoint trials.jsonl\n```";
    *answer = TranscriptEntry::Model {
        text: text.into(),
        rendered: Some(crate::markdown::parse(text, 100)),
        model: None,
    };
    for theme in [Theme::light(), Theme::dark()] {
        let buffer = render_buffer(&state, 150, 36, &theme);
        let screen = buffer_text(&buffer);
        let rows = screen.lines().collect::<Vec<_>>();
        let y = rows
            .iter()
            .position(|row| row.contains("uv run adapt"))
            .unwrap();
        assert!(rows[y - 1].contains("Shell"));
        assert!(rows[y + 1].contains("--checkpoint trials.jsonl"));
        for i in y - 1..=y + 1 {
            assert_eq!(buffer[(48, i as u16)].bg, theme.surface.panel);
        }
    }
}
