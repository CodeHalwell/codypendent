use chrono::Utc;
use codypendent_daemon::{
    approvals::{ApprovalBroker, ApprovalError},
    checkpoints,
    commands::{ApplyContext, CommandProcessor},
    db, inbox, ledger,
    principal::PeerPrincipal,
    questions::QuestionBroker,
    subscriptions::SubscriptionHub,
    worktrees::RunCheckpoint,
};
use codypendent_protocol::{
    Actor, AgentMode, ApprovalDecision, ApprovalId, ApprovalScope, ArtifactId, ArtifactRef,
    CheckpointId, CheckpointKind, ClientId, ClientRole, Command, CommandBody, CommandId,
    DataClassification, EventBody, ProposedAction, Risk, RiskLevel, RunDisposition, RunId,
    RunState, SessionId, WorkspaceId,
};
use sqlx::SqlitePool;
use std::time::Duration;
use tempfile::TempDir;

struct Fixture {
    root: TempDir,
    pool: SqlitePool,
    hub: SubscriptionHub,
    broker: ApprovalBroker,
    processor: CommandProcessor,
    session: SessionId,
}

fn context() -> ApplyContext {
    ApplyContext {
        client_id: ClientId::new(),
        role: ClientRole::Controller,
        principal: PeerPrincipal::from_uid(4242),
    }
}

fn command(body: CommandBody) -> Command {
    Command {
        command_id: CommandId::new(),
        idempotency_key: CommandId::new().to_string(),
        expected_revision: None,
        body,
    }
}

impl Fixture {
    async fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let pool = db::open_database(&root.path().join("test.db"))
            .await
            .unwrap();
        let hub = SubscriptionHub::new();
        let broker = ApprovalBroker::new().with_subscriptions(hub.clone());
        let processor = CommandProcessor::new(hub.clone(), broker.clone(), QuestionBroker::new());
        let outcome = processor
            .apply(
                &pool,
                context(),
                command(CommandBody::CreateSession {
                    workspace: WorkspaceId::new(),
                    title: "terminal approval".into(),
                    repository: Some(root.path().to_string_lossy().into()),
                    internal: false,
                    parent_session_id: None,
                    parent_run_id: None,
                }),
            )
            .await
            .unwrap();
        Self {
            root,
            pool,
            hub,
            broker,
            processor,
            session: outcome.created_session.unwrap(),
        }
    }

    async fn run(&self) -> RunId {
        let run = RunId::new();
        sqlx::query("INSERT INTO runs (id,session_id,objective,state,mode,model_policy,budget_json) VALUES (?,?,'fixture','WaitingForApproval','Build','default','{}')")
            .bind(run.to_string()).bind(self.session.to_string()).execute(&self.pool).await.unwrap();
        ledger::append_next_event(
            &self.pool,
            self.session,
            &Actor::System,
            &EventBody::RunStarted {
                run_id: run,
                objective: "fixture".into(),
                mode: AgentMode::Build,
            },
            Utc::now(),
        )
        .await
        .unwrap();
        run
    }

    async fn request(&self, run: RunId, tool: &str) -> Result<ApprovalId, ApprovalError> {
        self.broker
            .request(
                &self.pool,
                self.session,
                run,
                None,
                ProposedAction::McpToolCall {
                    server: "desktop".into(),
                    tool: tool.into(),
                    summary: "inspect the workspace".into(),
                    args: "{}".into(),
                },
                Risk {
                    level: RiskLevel::Medium,
                    reasons: vec![],
                },
                vec![],
                None,
            )
            .await
    }

    async fn state(&self, approval: ApprovalId) -> String {
        sqlx::query_scalar("SELECT state FROM approvals WHERE id=?")
            .bind(approval.to_string())
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    async fn inbox_state(&self, approval: ApprovalId) -> String {
        sqlx::query_scalar("SELECT state FROM inbox_entries WHERE dedup_key=?")
            .bind(inbox::derive_approval_dedup_key(approval))
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    async fn terminal(
        &self,
        run: RunId,
        state: RunState,
    ) -> Vec<codypendent_protocol::SessionEvent> {
        let disposition = match state {
            RunState::Completed => RunDisposition::Completed {
                summary: Some("done".into()),
            },
            RunState::Failed => RunDisposition::Failed {
                reason: "failed".into(),
                error: None,
            },
            _ => unreachable!(),
        };
        let body = EventBody::RunCompleted {
            run_id: run,
            disposition,
            chronicle: ArtifactRef {
                id: ArtifactId::new(),
                media_type: "application/json".into(),
                byte_length: 2,
                sha256: "00".repeat(32),
                sensitivity: DataClassification::Internal,
            },
        };
        ledger::append_run_terminal(
            &self.pool,
            self.session,
            &Actor::System,
            state,
            &body,
            Utc::now(),
        )
        .await
        .unwrap()
    }
}

#[tokio::test]
async fn cancel_command_expires_only_its_pending_requests_and_wakes_the_waiter() {
    let fixture = Fixture::new().await;
    let run = fixture.run().await;
    let other = fixture.run().await;
    let pending = fixture.request(run, "desktop.getWorkspace").await.unwrap();
    let other_pending = fixture
        .request(other, "desktop.getWorkspace")
        .await
        .unwrap();
    let approved = fixture.request(run, "desktop.listFeatures").await.unwrap();
    fixture
        .broker
        .resolve(
            &fixture.pool,
            approved,
            ApprovalDecision::Approve,
            ApprovalScope::Once,
            "fixture-user".into(),
        )
        .await
        .unwrap();
    let mut events = fixture.hub.subscribe(fixture.session);
    let broker = fixture.broker.clone();
    let waiter = tokio::spawn(async move { broker.await_decision(pending).await.unwrap() });
    let cancel = command(CommandBody::CancelRun { run_id: run });
    fixture
        .processor
        .apply(&fixture.pool, context(), cancel.clone())
        .await
        .unwrap();
    assert_eq!(
        tokio::time::timeout(Duration::from_millis(500), waiter)
            .await
            .unwrap()
            .unwrap(),
        ApprovalDecision::Reject
    );
    assert_eq!(fixture.state(pending).await, "expired");
    assert_eq!(fixture.inbox_state(pending).await, "Resolved");
    assert_eq!(fixture.state(approved).await, "approved");
    assert_eq!(fixture.state(other_pending).await, "pending");
    let mut resolutions = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let EventBody::ApprovalResolved {
            approval_id,
            decision,
        } = event.body
        {
            resolutions.push((approval_id, decision, event.actor));
        }
    }
    assert_eq!(
        resolutions,
        [(pending, ApprovalDecision::Reject, Actor::System)]
    );
    assert!(fixture
        .broker
        .resolve(
            &fixture.pool,
            pending,
            ApprovalDecision::Approve,
            ApprovalScope::Once,
            "late-user".into()
        )
        .await
        .is_err());
    assert!(
        matches!(fixture.request(run, "desktop.getWorkspace").await, Err(ApprovalError::RunTerminated { run_id }) if run_id == run)
    );
    fixture
        .processor
        .apply(&fixture.pool, context(), cancel)
        .await
        .unwrap();
    assert!(fixture
        .broker
        .expire_for_run(&fixture.pool, run, Utc::now())
        .await
        .unwrap()
        .is_empty());
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM events WHERE json_extract(body,'$.type')='ApprovalResolved' AND json_extract(body,'$.approval_id')=?").bind(pending.to_string()).fetch_one(&fixture.pool).await.unwrap();
    assert_eq!(count, 1);
}

#[tokio::test]
async fn failed_and_completed_runs_expire_requests_in_the_terminal_transaction() {
    for state in [RunState::Failed, RunState::Completed] {
        let fixture = Fixture::new().await;
        let run = fixture.run().await;
        let pending = fixture.request(run, "desktop.getWorkspace").await.unwrap();
        let events = fixture.terminal(run, state).await;
        assert_eq!(events.len(), 3);
        assert!(
            matches!(events[1].body, EventBody::ApprovalResolved { approval_id, decision: ApprovalDecision::Reject } if approval_id == pending)
        );
        assert!(matches!(events[2].body, EventBody::RunCompleted { .. }));
        assert_eq!(fixture.state(pending).await, "expired");
        assert_eq!(fixture.inbox_state(pending).await, "Resolved");
        fixture.broker.wake_resolutions(&events).await;
        assert_eq!(
            tokio::time::timeout(
                Duration::from_millis(100),
                fixture.broker.await_decision(pending)
            )
            .await
            .unwrap()
            .unwrap(),
            ApprovalDecision::Reject
        );
    }
}

#[tokio::test]
async fn settled_run_rejects_late_runtime_approval_but_preserves_explicit_checkpoint_restore() {
    let fixture = Fixture::new().await;
    let run = fixture.run().await;
    fixture.terminal(run, RunState::Completed).await;
    assert!(matches!(
        fixture.request(run, "desktop.getWorkspace").await,
        Err(ApprovalError::RunTerminated { .. })
    ));
    let checkpoint = RunCheckpoint {
        id: CheckpointId::new(),
        run_id: run,
        ordinal: 1,
        kind: CheckpointKind::Commit,
        commit_sha: "00".repeat(20),
        base_commit: "00".repeat(20),
        worktree_path: fixture.root.path().to_owned(),
        repository_path: fixture.root.path().to_owned(),
        created_at: Utc::now(),
    };
    let restore =
        checkpoints::prepare_restore(&fixture.pool, &fixture.broker, fixture.session, &checkpoint)
            .await
            .unwrap();
    assert!(fixture
        .broker
        .expire_for_run(&fixture.pool, run, Utc::now())
        .await
        .unwrap()
        .is_empty());
    assert!(fixture
        .broker
        .expire_orphaned(&fixture.pool, Utc::now())
        .await
        .unwrap()
        .is_empty());
    assert_eq!(fixture.state(restore).await, "pending");
    assert_eq!(fixture.inbox_state(restore).await, "Unread");
    fixture
        .broker
        .resolve(
            &fixture.pool,
            restore,
            ApprovalDecision::Approve,
            ApprovalScope::Once,
            "fixture-user".into(),
        )
        .await
        .unwrap();
    assert_eq!(fixture.state(restore).await, "approved");
}

#[derive(Debug)]
struct PendingReviewer {
    entered: std::sync::Arc<tokio::sync::Notify>,
    resume: std::sync::Arc<tokio::sync::Notify>,
}

#[async_trait::async_trait]
impl codypendent_daemon::auto_review::AutoReviewer for PendingReviewer {
    async fn review(
        &self,
        _: codypendent_daemon::auto_review::ReviewContext,
    ) -> codypendent_daemon::auto_review::ReviewOutcome {
        self.entered.notify_one();
        self.resume.notified().await;
        codypendent_daemon::auto_review::ReviewOutcome {
            approve: true,
            reason: "Exact local check.".into(),
            model: Some("test-reviewer".into()),
            prompt_tokens: Some(1),
            completion_tokens: Some(1),
        }
    }
}

#[tokio::test]
async fn cancellation_during_model_review_cannot_insert_a_new_approval_after_cleanup() {
    let fixture = Fixture::new().await;
    let run = fixture.run().await;
    let root = fixture.root.path().to_string_lossy().to_string();
    sqlx::query("INSERT INTO workspace_leases (id,repository_path,worktree_path,branch,base_commit,owner_run_id,mode,state,created_at,expires_at) VALUES ('lease',?,?,'test','base',?,'write','active','now','later')")
        .bind(&root).bind(&root).bind(run.to_string()).execute(&fixture.pool).await.unwrap();
    sqlx::query("UPDATE runs SET workspace_lease_id = 'lease' WHERE id=?")
        .bind(run.to_string())
        .execute(&fixture.pool)
        .await
        .unwrap();
    let entered = std::sync::Arc::new(tokio::sync::Notify::new());
    let resume = std::sync::Arc::new(tokio::sync::Notify::new());
    let broker =
        fixture
            .broker
            .clone()
            .with_auto_review(codypendent_daemon::auto_review::AutoReview {
                reviewer: std::sync::Arc::new(PendingReviewer {
                    entered: entered.clone(),
                    resume: resume.clone(),
                }),
                global_policy: fixture.root.path().join("policy.toml"),
                repository: fixture.root.path().to_owned(),
                reviewer_model: None,
            });
    let pool = fixture.pool.clone();
    let session = fixture.session;
    let request = tokio::spawn(async move {
        broker
            .request(
                &pool,
                session,
                run,
                None,
                ProposedAction::ExecuteCommand {
                    program: "git".into(),
                    args: vec!["diff".into()],
                    environment: vec![],
                    cwd: Some(root),
                },
                Risk {
                    level: RiskLevel::Medium,
                    reasons: vec![],
                },
                vec![codypendent_daemon::policy::Capability::CommandExecute(
                    codypendent_daemon::policy::PolicyEngine::with_defaults().command_scope(),
                )],
                None,
            )
            .await
    });
    tokio::time::timeout(Duration::from_millis(500), entered.notified())
        .await
        .unwrap();
    fixture
        .processor
        .apply(
            &fixture.pool,
            context(),
            command(CommandBody::CancelRun { run_id: run }),
        )
        .await
        .unwrap();
    resume.notify_one();
    assert!(
        matches!(request.await.unwrap(), Err(ApprovalError::RunTerminated { run_id }) if run_id == run)
    );
    let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM approvals WHERE run_id=?")
        .bind(run.to_string())
        .fetch_one(&fixture.pool)
        .await
        .unwrap();
    assert_eq!(rows, 0);
}

#[tokio::test]
async fn a_legacy_terminal_orphan_cannot_be_approved_before_scoped_expiry() {
    let fixture = Fixture::new().await;
    let run = fixture.run().await;
    let pending = fixture.request(run, "desktop.getWorkspace").await.unwrap();
    sqlx::query("UPDATE runs SET state='Cancelled' WHERE id=?")
        .bind(run.to_string())
        .execute(&fixture.pool)
        .await
        .unwrap();
    assert!(
        matches!(fixture.broker.resolve(&fixture.pool, pending, ApprovalDecision::Approve, ApprovalScope::Once, "late-user".into()).await, Err(ApprovalError::RunTerminated { run_id }) if run_id == run)
    );
    assert_eq!(fixture.state(pending).await, "pending");
    assert_eq!(
        fixture
            .broker
            .expire_for_run(&fixture.pool, run, Utc::now())
            .await
            .unwrap(),
        [pending]
    );
    assert_eq!(fixture.state(pending).await, "expired");
    assert_eq!(fixture.inbox_state(pending).await, "Resolved");
}
