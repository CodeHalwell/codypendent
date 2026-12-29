use super::*;
use crate::daemon::{DaemonFrame, FrameSink};
use codypendent_protocol::{
    Actor, ArtifactRef, ChangeSetId, DataClassification, EventBody, ProposedAction, Risk,
    RiskLevel, RunDisposition, RunId, SessionEvent,
};

fn task() -> Task {
    Task {
        objective: "Implement the parser".into(),
        model: ModelId("fixture".into()),
    }
}

fn artifact() -> ArtifactRef {
    ArtifactRef {
        id: ArtifactId::new(),
        media_type: "text/x-diff".into(),
        byte_length: 10,
        sha256: "a".repeat(64),
        sensitivity: DataClassification::Public,
    }
}

fn emit(job: &Arc<Job>, body: EventBody) {
    emit_at(job, body, 1);
}

fn emit_at(job: &Arc<Job>, body: EventBody, sequence: u64) {
    Sink(Arc::downgrade(job)).emit(DaemonFrame::Event {
        session_id: None,
        event: Box::new(SessionEvent {
            sequence,
            occurred_at: chrono::Utc::now(),
            causation_id: None,
            correlation_id: None,
            actor: Actor::System,
            body,
        }),
    });
}

#[test]
fn batch_limits_and_nonblank_tasks_are_checked_before_launch() {
    assert!(validate_tasks(&[]).is_err());
    assert!(validate_tasks(&[task()]).is_ok());
    assert!(validate_tasks(&vec![task(); 5]).is_err());
    assert!(validate_tasks(&[
        task(),
        Task {
            objective: " ".into(),
            ..task()
        }
    ])
    .is_err());
    assert!(validate_tasks(&[task(), task()]).is_ok());
}

#[test]
fn approvals_stay_with_their_own_agent_and_completed_jobs_keep_their_patch() {
    let job = Job::new(task());
    let sibling = Job::new(task());
    let approval_id = ApprovalId::new();
    emit(
        &job,
        EventBody::ApprovalRequested {
            approval_id,
            action: ProposedAction::ReadFiles {
                paths: vec!["demo".into()],
            },
            risk: Risk {
                level: RiskLevel::Low,
                reasons: vec![],
            },
            pattern: None,
        },
    );
    assert!(job.view().pending_approval(approval_id, 1));
    assert!(!sibling.view().pending_approval(approval_id, 1));
    assert!(!job.view().pending_approval(approval_id, 2));
    emit(
        &job,
        EventBody::ApprovalResolved {
            approval_id,
            decision: ApprovalDecision::Reject,
        },
    );
    assert!(!job.view().pending_approval(approval_id, 1));
    let run_id = RunId::new();
    emit(
        &job,
        EventBody::ModelStreamDelta {
            run_id,
            thought: true,
            text: "hidden".into(),
        },
    );
    let patch = artifact();
    emit(
        &job,
        EventBody::PatchProposed {
            run_id,
            changeset_id: ChangeSetId::new(),
            artifact: patch.clone(),
            files: vec!["src/a.rs".into()],
            additions: 1,
            deletions: 0,
            preview: "+text".into(),
            preview_truncated: false,
        },
    );
    emit(
        &job,
        EventBody::RunCompleted {
            run_id,
            disposition: RunDisposition::Completed { summary: None },
            chronicle: artifact(),
        },
    );
    job.cancel();
    assert!(job.view().phase == Phase::Completed);
    assert_eq!(job.view().patch.as_ref().unwrap().artifact.id, patch.id);
    assert!(!serde_json::to_string(&*job.view())
        .unwrap()
        .contains("hidden"));
    assert!(!sibling.view().terminal());
}

#[test]
fn cancellation_before_connection_prevents_start_and_disconnect_is_not_success() {
    let stopped = Job::new(task());
    stopped.cancel();
    assert!(stopped.cancelled_before_start());
    assert!(stopped.view().phase == Phase::Cancelled);
    let lost = Job::new(task());
    Sink(Arc::downgrade(&lost)).emit(DaemonFrame::Disconnected {
        reason: "lost socket".into(),
    });
    assert!(lost.view().phase == Phase::Interrupted);
    assert_eq!(lost.view().error.as_deref(), Some("lost socket"));
}

#[test]
fn reissued_prompts_invalidate_older_cards_and_retire_on_resolution() {
    let job = Job::new(task());
    let question_id = QuestionId::new();
    let run_id = RunId::new();
    let prompt = EventBody::QuestionAsked {
        run_id,
        question_id,
        questions: vec![],
    };
    emit_at(&job, prompt.clone(), 1);
    assert!(job.view().pending_question(question_id, 1));
    emit_at(&job, prompt, 2);
    assert!(!job.view().pending_question(question_id, 1));
    assert!(job.view().pending_question(question_id, 2));
    let value = serde_json::to_value(&*job.view()).unwrap();
    assert_eq!(value["questions"].as_array().unwrap().len(), 1);
    assert_eq!(value["questions"][0]["revision"], 2);
    assert_eq!(
        value["questions"][0]["question_id"],
        question_id.to_string()
    );
    emit_at(
        &job,
        EventBody::QuestionResolved {
            question_id,
            outcome: QuestionOutcome::Rejected { feedback: None },
        },
        3,
    );
    assert!(!job.view().pending_question(question_id, 2));
}

/// Run explicitly against the loopback fixture. Both providers wait on a
/// barrier before returning separate workspace.write_file calls.
#[tokio::test]
#[ignore = "needs a private daemon with local-alpha/local-beta and a disposable Git checkout"]
async fn parallel_live_smoke() {
    use std::time::{Duration, Instant};
    let repo = std::env::var("CODY_AGENTS_SMOKE_REPO").unwrap();
    let root = std::path::Path::new(&repo);
    assert!(root.join(".git").is_dir());
    for key in [
        "CODYPENDENT_SOCKET",
        "CODYPENDENT_DATA_DIR",
        "CODYPENDENT_CONFIG_DIR",
    ] {
        assert!(std::env::var_os(key).is_some());
    }
    let tasks = ["local-alpha", "local-beta"].map(|model| {
        assert!(!root.join(format!("{model}.txt")).exists());
        Task {
            objective: format!(
                "CODY_PARALLEL_EDIT Create {model}.txt containing Output from {model}."
            ),
            model: ModelId(model.into()),
        }
    });
    let state = AgentState::default();
    let batch = state.launch(repo.clone(), tasks.to_vec()).unwrap();
    assert!(state.launch(repo.clone(), tasks.to_vec()).is_err());
    let jobs: Vec<_> = batch
        .iter()
        .map(|v| state.job(&repo, v.id).unwrap())
        .collect();
    let deadline = Instant::now() + Duration::from_secs(120);
    while jobs.iter().any(|j| !j.view().terminal()) && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    for job in &jobs {
        job.cancel();
    }
    for job in &jobs {
        let view = job.view();
        let model = &view.task.model.0;
        eprintln!("{model} • {}", serde_json::to_string(&*view).unwrap());
        assert!(view.phase == Phase::Completed);
        let preview = serde_json::to_value(view.patch.as_ref().unwrap()).unwrap();
        let file = format!("{model}.txt");
        assert_eq!(preview["files"], serde_json::json!([file]));
        assert!(preview["preview"]
            .as_str()
            .unwrap()
            .contains(&format!("Output from {model}")));
        assert!(!root.join(file).exists());
    }
    assert_ne!(
        jobs[0].view().session.unwrap(),
        jobs[1].view().session.unwrap()
    );
    assert_ne!(jobs[0].view().run.unwrap(), jobs[1].view().run.unwrap());
}
