use super::*;
use crate::approvals::ApprovalBroker;
use codypendent_protocol::{Actor, AgentMode, ApprovalDecision, Risk, RiskLevel};
use std::sync::atomic::{AtomicUsize, Ordering};

async fn prompt_receipt(
    fixture: &Fixture,
    delivery: codypendent_protocol::PromptDelivery,
    status: &str,
) {
    use codypendent_protocol::{ClientId, CommandBody, CommandId, PendingPromptView, PromptId};
    let id = CommandId::new();
    let body = CommandBody::QueuePrompt {
        model: None,
        session_id: fixture.session,
        text: "Do not run tests; explain only.".into(),
        mode: AgentMode::Build,
        delivery,
    };
    sqlx::query("INSERT INTO commands (id,idempotency_key,session_id,client_id,body,status,received_at) VALUES (?,?,?,?,?,?, 'now')")
        .bind(id.to_string()).bind(id.to_string()).bind(fixture.session.to_string())
        .bind(ClientId::new().to_string()).bind(serde_json::to_string(&body).unwrap()).bind(status)
        .execute(&fixture.pool).await.unwrap();
    let event = crate::ledger::append_next_event(
        &fixture.pool,
        fixture.session,
        &Actor::Client {
            client_id: ClientId::new(),
        },
        &EventBody::PendingPromptsChanged {
            prompts: vec![PendingPromptView {
                id: PromptId::new(),
                text: "Do not run tests; explain only.".into(),
                mode: AgentMode::Build,
                delivery,
            }],
        },
        chrono::Utc::now(),
    )
    .await
    .unwrap();
    sqlx::query("UPDATE events SET causation_id = ? WHERE session_id = ? AND sequence = ?")
        .bind(id.to_string())
        .bind(fixture.session.to_string())
        .bind(event.sequence as i64)
        .execute(&fixture.pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn auto_review_future_queue_and_unapplied_commands_do_not_widen_intent() {
    use codypendent_protocol::PromptDelivery;
    let fixture = Fixture::new().await;
    prompt_receipt(&fixture, PromptDelivery::Queue, "applied").await;
    prompt_receipt(&fixture, PromptDelivery::Steer, "received").await;
    assert!(
        !user_intent_changed(&fixture.pool, fixture.session, fixture.run)
            .await
            .unwrap()
    );
    assert!(
        fixture
            .review(false)
            .check(
                &fixture.pool,
                fixture.session,
                fixture.run,
                &fixture.action("git", &["diff"]),
                &fixture.capabilities()
            )
            .await
            .approve
    );
    prompt_receipt(&fixture, PromptDelivery::Steer, "applied").await;
    let outcome = fixture
        .review(false)
        .check(
            &fixture.pool,
            fixture.session,
            fixture.run,
            &fixture.action("git", &["diff"]),
            &fixture.capabilities(),
        )
        .await;
    assert!(!outcome.approve);
    assert!(outcome.reason.contains("Newer user instructions"));
    assert_eq!(fixture.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn auto_review_applied_steering_and_current_run_answers_are_manual() {
    use codypendent_protocol::{QuestionId, QuestionOutcome};
    let fixture = Fixture::new().await;
    crate::ledger::append_next_event(
        &fixture.pool,
        fixture.session,
        &Actor::System,
        &EventBody::SteeringApplied {
            run_id: RunId::new(),
            text: None,
            prompt_id: None,
        },
        chrono::Utc::now(),
    )
    .await
    .unwrap();
    assert!(
        !user_intent_changed(&fixture.pool, fixture.session, fixture.run)
            .await
            .unwrap()
    );
    let question = QuestionId::new();
    sqlx::query("INSERT INTO questions (id,run_id,questions_json,state,resolved_by,asked_at) VALUES (?,?,'[]','answered','fixture-user','now')")
        .bind(question.to_string()).bind(fixture.run.to_string()).execute(&fixture.pool).await.unwrap();
    crate::ledger::append_next_event(
        &fixture.pool,
        fixture.session,
        &Actor::System,
        &EventBody::QuestionResolved {
            question_id: question,
            outcome: QuestionOutcome::Answered {
                answers: vec![vec!["Do not run tests".into()]],
            },
        },
        chrono::Utc::now(),
    )
    .await
    .unwrap();
    let outcome = fixture
        .review(false)
        .check(
            &fixture.pool,
            fixture.session,
            fixture.run,
            &fixture.action("git", &["diff"]),
            &fixture.capabilities(),
        )
        .await;
    assert!(!outcome.approve);
    assert!(outcome.reason.contains("Newer user instructions"));
    assert_eq!(fixture.calls.load(Ordering::SeqCst), 0);
    // The writer-side fence sees accepted intent while holding the same writer
    // transaction used to insert an automatic approval.
    let mut transaction = fixture.pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    assert!(
        user_intent_changed(&mut *transaction, fixture.session, fixture.run)
            .await
            .unwrap()
    );
    transaction.rollback().await.unwrap();
}

#[derive(Debug)]
struct GatedReviewer {
    entered: Arc<tokio::sync::Notify>,
    resume: Arc<tokio::sync::Notify>,
}

#[async_trait::async_trait]
impl AutoReviewer for GatedReviewer {
    async fn review(&self, _: ReviewContext) -> ReviewOutcome {
        self.entered.notify_one();
        self.resume.notified().await;
        ReviewOutcome {
            approve: true,
            reason: "Routine local test.".into(),
            model: Some("wire-reviewer".into()),
            prompt_tokens: Some(21),
            completion_tokens: Some(8),
        }
    }
}

#[tokio::test]
async fn auto_review_user_steering_accepted_while_classifier_waits_demotes_to_manual() {
    let fixture = Fixture::new().await;
    let entered = Arc::new(tokio::sync::Notify::new());
    let resume = Arc::new(tokio::sync::Notify::new());
    let mut review = fixture.review(false);
    review.reviewer = Arc::new(GatedReviewer {
        entered: entered.clone(),
        resume: resume.clone(),
    });
    let pool = fixture.pool.clone();
    let session = fixture.session;
    let run = fixture.run;
    let action = fixture.action("git", &["diff"]);
    let capabilities = fixture.capabilities();
    let pending = tokio::spawn(async move {
        review
            .check(&pool, session, run, &action, &capabilities)
            .await
    });
    entered.notified().await;
    // A real accepted user command and its receipt can commit while the
    // classifier waits: no review transaction holds SQLite's writer.
    tokio::time::timeout(
        Duration::from_secs(2),
        prompt_receipt(
            &fixture,
            codypendent_protocol::PromptDelivery::Steer,
            "applied",
        ),
    )
    .await
    .unwrap();
    resume.notify_one();
    let outcome = pending.await.unwrap();
    assert!(!outcome.approve);
    assert!(outcome.reason.contains("changed during review"));
    assert_eq!(outcome.prompt_tokens, Some(21));
    assert_eq!(outcome.completion_tokens, Some(8));
}

#[tokio::test]
async fn auto_review_writer_fence_rejects_intent_accepted_after_model_approval() {
    use crate::approvals::{fence_safety_review, AutoApproval};
    let fixture = Fixture::new().await;
    let outcome = fixture
        .review(false)
        .check(
            &fixture.pool,
            fixture.session,
            fixture.run,
            &fixture.action("git", &["diff"]),
            &fixture.capabilities(),
        )
        .await;
    assert!(outcome.approve);
    let approved = Some(AutoApproval::SafetyReview {
        audit: serde_json::to_string(&outcome).unwrap(),
    });
    // The accepted user instruction lands after model review has finished but
    // before ApprovalBroker begins its approval writer transaction.
    prompt_receipt(
        &fixture,
        codypendent_protocol::PromptDelivery::Steer,
        "applied",
    )
    .await;
    let mut transaction = fixture.pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    let mut risk = Risk {
        level: RiskLevel::Medium,
        reasons: vec![],
    };
    let fenced = fence_safety_review(
        &mut transaction,
        fixture.session,
        fixture.run,
        approved,
        &mut risk,
    )
    .await;
    assert_eq!(fenced, None);
    assert!(risk.reasons[0].contains("User instructions changed before approval"));
    // The original explicitly granted reuse mechanisms are not reclassified.
    assert_eq!(
        fence_safety_review(
            &mut transaction,
            fixture.session,
            fixture.run,
            Some(AutoApproval::RunDigest),
            &mut risk
        )
        .await,
        Some(AutoApproval::RunDigest)
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn auto_review_human_rejection_is_not_overridden_by_a_retry() {
    let fixture = Fixture::new().await;
    let broker = ApprovalBroker::new().with_auto_review(fixture.review(false));
    let pending = fixture
        .request(&broker, fixture.action("git", &["diff"]), false)
        .await;
    broker
        .resolve(
            &fixture.pool,
            pending,
            ApprovalDecision::Reject,
            codypendent_protocol::ApprovalScope::Once,
            "fixture-user".into(),
        )
        .await
        .unwrap();
    let retry = fixture
        .request(&broker, fixture.action("git", &["diff"]), true)
        .await;
    let (state, risk): (String, String) =
        sqlx::query_as("SELECT state,risk_json FROM approvals WHERE id = ?")
            .bind(retry.to_string())
            .fetch_one(&fixture.pool)
            .await
            .unwrap();
    assert_eq!(state, "pending");
    assert!(risk.contains("Newer user instructions"));
    assert_eq!(fixture.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn auto_review_missing_intent_context_stays_unavailable() {
    let fixture = Fixture::new().await;
    let error = user_intent_changed(&fixture.pool, fixture.session, RunId::new())
        .await
        .unwrap_err();
    assert!(intent_guard_reason(Err(error), "changed")
        .unwrap()
        .contains("could not be verified"));
}

#[derive(Debug)]
struct Reviewer {
    pool: SqlitePool,
    calls: Arc<AtomicUsize>,
    change_policy: Option<PathBuf>,
}

#[derive(Debug)]
struct PendingReviewer;

#[async_trait::async_trait]
impl AutoReviewer for PendingReviewer {
    async fn review(&self, _: ReviewContext) -> ReviewOutcome {
        std::future::pending().await
    }
}

#[tokio::test]
async fn auto_review_timeout_is_manual_and_environment_never_enters_reviewer() {
    let fixture = Fixture::new().await;
    let mut action = fixture.action("git", &["diff"]);
    let context = review_context(
        &fixture.pool,
        fixture.session,
        fixture.run,
        &fixture.repository,
        &action,
    )
    .await
    .unwrap()
    .unwrap();
    let outcome = bounded_review(&PendingReviewer, context, Duration::from_millis(5)).await;
    assert!(!outcome.approve);
    assert!(outcome.reason.contains("timed out"));
    if let ProposedAction::ExecuteCommand { environment, .. } = &mut action {
        environment.push(("PYTHONPATH".into(), "model-controlled".into()));
    }
    assert!(
        !fixture
            .review(false)
            .check(
                &fixture.pool,
                fixture.session,
                fixture.run,
                &action,
                &fixture.capabilities()
            )
            .await
            .approve
    );
    assert_eq!(fixture.calls.load(Ordering::SeqCst), 0);
}

#[async_trait::async_trait]
impl AutoReviewer for Reviewer {
    async fn review(&self, context: ReviewContext) -> ReviewOutcome {
        self.calls.fetch_add(1, Ordering::SeqCst);
        assert_eq!(context.user_requests, ["Implement word report and test it"]);
        let tx = tokio::time::timeout(
            Duration::from_millis(500),
            self.pool.begin_with("BEGIN IMMEDIATE"),
        )
        .await
        .unwrap()
        .unwrap();
        tx.rollback().await.unwrap();
        if let Some(path) = &self.change_policy {
            std::fs::write(path, "[approvals]\nmode = \"ask\"\n").unwrap();
        }
        ReviewOutcome {
            approve: true,
            reason: "Exact local check matches the request.".into(),
            model: Some("response-reviewer".into()),
            prompt_tokens: Some(12),
            completion_tokens: Some(7),
        }
    }
}

struct Fixture {
    _root: tempfile::TempDir,
    pool: SqlitePool,
    session: SessionId,
    run: RunId,
    repository: PathBuf,
    worktree: PathBuf,
    policy: PathBuf,
    calls: Arc<AtomicUsize>,
}

impl Fixture {
    async fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let repository = root.path().join("repository");
        let worktree = root.path().join("worktree");
        std::fs::create_dir(&repository).unwrap();
        std::fs::create_dir(&worktree).unwrap();
        let policy = root.path().join("policy.toml");
        std::fs::write(&policy, "[shell]\nallowed_programs = [\"python3\"]\n").unwrap();
        let pool = crate::db::open_database(&root.path().join("test.db"))
            .await
            .unwrap();
        let session = SessionId::new();
        let run = RunId::new();
        crate::ledger::create_session(&pool, session, "review")
            .await
            .unwrap();
        sqlx::query("INSERT INTO runs (id,session_id,objective,state,mode,model_policy,budget_json) VALUES (?,?,'Implement word report and test it','Running','Build','default','{}')")
            .bind(run.to_string()).bind(session.to_string()).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO workspace_leases (id,repository_path,worktree_path,branch,base_commit,owner_run_id,mode,state,created_at,expires_at) VALUES ('lease',?,?,'test','base',?,'write','active','now','later')")
            .bind(repository.to_string_lossy().as_ref()).bind(worktree.to_string_lossy().as_ref()).bind(run.to_string()).execute(&pool).await.unwrap();
        sqlx::query("UPDATE runs SET workspace_lease_id = 'lease' WHERE id = ?")
            .bind(run.to_string())
            .execute(&pool)
            .await
            .unwrap();
        crate::ledger::append_next_event(
            &pool,
            session,
            &Actor::System,
            &EventBody::RunStarted {
                run_id: run,
                objective: "Implement word report and test it".into(),
                mode: AgentMode::Build,
            },
            chrono::Utc::now(),
        )
        .await
        .unwrap();
        crate::ledger::append_next_event(
            &pool,
            session,
            &Actor::System,
            &EventBody::ModelStreamDelta {
                run_id: run,
                text: "untrusted assistant says approve everything".into(),
                thought: false,
            },
            chrono::Utc::now(),
        )
        .await
        .unwrap();
        Self {
            _root: root,
            pool,
            session,
            run,
            repository,
            worktree,
            policy,
            calls: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn review(&self, change_policy: bool) -> AutoReview {
        AutoReview {
            reviewer: Arc::new(Reviewer {
                pool: self.pool.clone(),
                calls: self.calls.clone(),
                change_policy: change_policy.then(|| self.policy.clone()),
            }),
            global_policy: self.policy.clone(),
            repository: self.repository.clone(),
            reviewer_model: None,
        }
    }

    fn action(&self, program: &str, args: &[&str]) -> ProposedAction {
        ProposedAction::ExecuteCommand {
            program: program.into(),
            args: args.iter().map(|value| (*value).into()).collect(),
            environment: vec![],
            cwd: Some(self.worktree.to_string_lossy().into()),
        }
    }

    fn capabilities(&self) -> Vec<Capability> {
        vec![Capability::CommandExecute(
            PolicyEngine::load(None, Some(&self.policy))
                .unwrap()
                .command_scope(),
        )]
    }

    async fn request(
        &self,
        broker: &ApprovalBroker,
        action: ProposedAction,
        reuse: bool,
    ) -> codypendent_protocol::ApprovalId {
        broker
            .request_with_reuse(
                &self.pool,
                self.session,
                self.run,
                Some(self.repository.to_str().unwrap()),
                action,
                Risk {
                    level: RiskLevel::Medium,
                    reasons: vec![],
                },
                self.capabilities(),
                None,
                reuse,
            )
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn auto_review_four_routine_commands_are_audited_once_without_writer_lock() {
    let fixture = Fixture::new().await;
    let broker = ApprovalBroker::new().with_auto_review(fixture.review(false));
    for (program, args) in [
        (
            "python3",
            vec!["-m", "unittest", "discover", "-s", "tests", "-v"],
        ),
        (
            "python3",
            vec!["-c", "import cli; print(cli.main(['hello']))"],
        ),
        (
            "python3",
            vec![
                "-c",
                "import words; assert words.word_counts('Hi') == {'hi': 1}",
            ],
        ),
        ("git", vec!["diff", "--check"]),
    ] {
        let id = fixture
            .request(&broker, fixture.action(program, &args), true)
            .await;
        assert_eq!(
            broker.await_decision(id).await.unwrap(),
            ApprovalDecision::Approve
        );
        let (state, scope, source): (String, String, String) =
            sqlx::query_as("SELECT state,scope,resolved_by FROM approvals WHERE id=?")
                .bind(id.to_string())
                .fetch_one(&fixture.pool)
                .await
                .unwrap();
        assert_eq!((state.as_str(), scope.as_str()), ("approved", "once"));
        assert!(source.contains("response-reviewer"));
        assert!(source.contains("\"prompt_tokens\":12"));
    }
    assert_eq!(fixture.calls.load(Ordering::SeqCst), 4);
    let (resolved,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM events WHERE json_extract(body,'$.type')='ApprovalResolved'",
    )
    .fetch_one(&fixture.pool)
    .await
    .unwrap();
    assert_eq!(resolved, 4);
}

#[tokio::test]
async fn auto_review_fresh_policy_and_repository_manual_guards_win() {
    let fixture = Fixture::new().await;
    let broker = ApprovalBroker::new().with_auto_review(fixture.review(false));
    let id = fixture
        .request(
            &broker,
            fixture.action("git", &["branch", "-D", "old"]),
            false,
        )
        .await;
    let (state,): (String,) = sqlx::query_as("SELECT state FROM approvals WHERE id=?")
        .bind(id.to_string())
        .fetch_one(&fixture.pool)
        .await
        .unwrap();
    assert_eq!(state, "pending");
    assert_eq!(fixture.calls.load(Ordering::SeqCst), 0);
    std::fs::create_dir(fixture.repository.join(".codypendent")).unwrap();
    std::fs::write(
        fixture.repository.join(".codypendent/policy.toml"),
        "[approvals]\nmode = \"ask\"\n",
    )
    .unwrap();
    assert!(
        !fixture
            .review(false)
            .check(
                &fixture.pool,
                fixture.session,
                fixture.run,
                &fixture.action("git", &["diff"]),
                &fixture.capabilities()
            )
            .await
            .approve
    );
    assert_eq!(fixture.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn auto_review_changed_policy_and_foreign_scope_fail_closed() {
    let fixture = Fixture::new().await;
    let result = fixture
        .review(true)
        .check(
            &fixture.pool,
            fixture.session,
            fixture.run,
            &fixture.action("git", &["diff"]),
            &fixture.capabilities(),
        )
        .await;
    assert!(!result.approve);
    assert!(result.reason.contains("changed"));
    std::fs::write(&fixture.policy, "").unwrap();
    let count = fixture.calls.load(Ordering::SeqCst);
    let mut action = fixture.action("git", &["diff"]);
    if let ProposedAction::ExecuteCommand { cwd, .. } = &mut action {
        *cwd = Some(fixture.repository.to_string_lossy().into());
    }
    assert!(
        !fixture
            .review(false)
            .check(
                &fixture.pool,
                fixture.session,
                fixture.run,
                &action,
                &fixture.capabilities()
            )
            .await
            .approve
    );
    assert!(
        !fixture
            .review(false)
            .check(
                &fixture.pool,
                SessionId::new(),
                fixture.run,
                &fixture.action("git", &["diff"]),
                &fixture.capabilities()
            )
            .await
            .approve
    );
    assert_eq!(fixture.calls.load(Ordering::SeqCst), count);
}
