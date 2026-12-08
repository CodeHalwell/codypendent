use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use codypendent_protocol::{EventBody, ProposedAction, RunId, SessionId};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

use crate::policy::{ApprovalMode, Capability, PolicyEngine};

#[derive(Debug, Serialize)]
pub struct ReviewContext {
    pub user_requests: Vec<String>,
    pub earlier_requests_omitted: bool,
    pub repository: String,
    pub worktree: String,
    pub action: ProposedAction,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReviewOutcome {
    pub approve: bool,
    pub reason: String,
    pub model: Option<String>,
    pub prompt_tokens: Option<u64>,
    pub completion_tokens: Option<u64>,
}

impl ReviewOutcome {
    pub fn manual(reason: &str) -> Self {
        Self {
            approve: false,
            reason: reason.into(),
            model: None,
            prompt_tokens: None,
            completion_tokens: None,
        }
    }
}

#[async_trait::async_trait]
pub trait AutoReviewer: Send + Sync + std::fmt::Debug {
    async fn review(&self, context: ReviewContext) -> ReviewOutcome;
}

#[derive(Debug)]
pub struct ManualReviewer(pub &'static str);

#[async_trait::async_trait]
impl AutoReviewer for ManualReviewer {
    async fn review(&self, _: ReviewContext) -> ReviewOutcome {
        ReviewOutcome::manual(self.0)
    }
}

#[derive(Debug, Clone)]
pub struct AutoReview {
    pub reviewer: Arc<dyn AutoReviewer>,
    pub global_policy: PathBuf,
    pub repository: PathBuf,
    pub reviewer_model: Option<String>,
}

impl AutoReview {
    pub async fn check(
        &self,
        pool: &SqlitePool,
        session: SessionId,
        run: RunId,
        action: &ProposedAction,
        capabilities: &[Capability],
    ) -> ReviewOutcome {
        let local = self.repository.join(".codypendent/policy.toml");
        let policy = match PolicyEngine::load(Some(&local), Some(&self.global_policy)) {
            Ok(policy) => policy,
            Err(_) => {
                return ReviewOutcome::manual("Auto review unavailable: invalid approval policy")
            }
        };
        let settings = policy.approval_settings();
        if settings.mode != ApprovalMode::Auto || !eligible(action, capabilities) {
            return ReviewOutcome::manual("Manual approval required for this action");
        }
        if settings.reviewer_model != self.reviewer_model {
            return ReviewOutcome::manual(
                "Reviewer selection changed; manual approval required for this run",
            );
        }
        if let Some(reason) = intent_guard_reason(
            user_intent_changed(pool, session, run).await,
            "Newer user instructions require manual approval for this run",
        ) {
            return ReviewOutcome::manual(reason);
        }
        let context = match review_context(pool, session, run, &self.repository, action).await {
            Ok(Some(context)) => context,
            _ => {
                return ReviewOutcome::manual(
                    "Auto review unavailable: trusted run context is incomplete",
                )
            }
        };
        let outcome =
            bounded_review(self.reviewer.as_ref(), context, Duration::from_secs(20)).await;
        if let Some(reason) = intent_guard_reason(
            user_intent_changed(pool, session, run).await,
            "User instructions changed during review; manual approval required",
        ) {
            return require_manual(outcome, reason);
        }
        match PolicyEngine::load(Some(&local), Some(&self.global_policy)) {
            Ok(current) if current.policy_version() == policy.policy_version() => outcome,
            _ => require_manual(
                outcome,
                "Approval policy changed during review; manual approval required",
            ),
        }
    }
}

fn require_manual(mut outcome: ReviewOutcome, reason: &str) -> ReviewOutcome {
    outcome.approve = false;
    outcome.reason = reason.into();
    outcome
}

pub(crate) fn intent_guard_reason(
    result: Result<bool, sqlx::Error>,
    changed_reason: &'static str,
) -> Option<&'static str> {
    match result {
        Ok(false) => None,
        Ok(true) => Some(changed_reason),
        Err(_) => Some("Auto review unavailable: newer user instructions could not be verified"),
    }
}

/// The reviewer has only launch objectives, so never infer permission after
/// accepted steering/answers changed that intent. The same query is repeated
/// under the approval writer transaction to fence submissions after review.
pub(crate) async fn user_intent_changed<'e, E>(
    executor: E,
    session: SessionId,
    run: RunId,
) -> Result<bool, sqlx::Error>
where
    E: sqlx::Executor<'e, Database = sqlx::Sqlite>,
{
    sqlx::query_scalar::<_, Option<bool>>(
        "WITH launch AS (SELECT sequence FROM events WHERE session_id = ? \
         AND json_extract(body, '$.type') = 'RunStarted' AND json_extract(body, '$.run_id') = ? \
         ORDER BY sequence DESC LIMIT 1) \
         SELECT CASE WHEN NOT EXISTS (SELECT 1 FROM launch) THEN NULL ELSE EXISTS ( \
           SELECT 1 FROM events e CROSS JOIN launch \
           LEFT JOIN commands c ON c.id = e.causation_id AND c.status = 'applied' \
           WHERE e.session_id = ? AND e.sequence > launch.sequence AND ( \
             (json_extract(e.body, '$.type') IN ('SteeringQueued', 'SteeringApplied') \
               AND json_extract(e.body, '$.run_id') = ?) \
             OR (json_extract(e.body, '$.type') = 'QuestionResolved' AND EXISTS ( \
               SELECT 1 FROM questions q WHERE q.id = json_extract(e.body, '$.question_id') \
               AND q.run_id = ? AND q.state IN ('answered', 'rejected') AND q.resolved_by IS NOT NULL)) \
             OR (json_extract(e.body, '$.type') = 'ApprovalResolved' \
               AND json_extract(e.body, '$.decision.type') = 'Reject' AND EXISTS ( \
               SELECT 1 FROM approvals a WHERE a.id = json_extract(e.body, '$.approval_id') \
               AND a.run_id = ? AND a.state = 'rejected' AND a.resolved_by IS NOT NULL \
               AND a.resolved_by NOT LIKE 'auto:%')) \
             OR (json_extract(e.body, '$.type') = 'PendingPromptsChanged' AND ( \
               (json_extract(c.body, '$.type') = 'QueuePrompt' AND json_extract(c.body, '$.delivery.type') = 'Steer') \
               OR json_extract(c.body, '$.type') = 'PromoteQueuedPrompt' \
               OR (json_extract(c.body, '$.type') = 'UpdateQueuedPrompt' AND EXISTS ( \
                 SELECT 1 FROM json_each(e.body, '$.prompts') p \
                 WHERE json_extract(p.value, '$.id') = json_extract(c.body, '$.prompt_id') \
                 AND json_extract(p.value, '$.delivery.type') = 'Steer')) \
             )) \
           ) \
         ) END",
    )
    .bind(session.to_string())
    .bind(run.to_string())
    .bind(session.to_string())
    .bind(run.to_string())
    .bind(run.to_string())
    .bind(run.to_string())
    .fetch_one(executor)
    .await?
    .ok_or(sqlx::Error::RowNotFound)
}

async fn bounded_review(
    reviewer: &dyn AutoReviewer,
    context: ReviewContext,
    timeout: Duration,
) -> ReviewOutcome {
    match tokio::time::timeout(timeout, reviewer.review(context)).await {
        Ok(outcome) => sanitize(outcome),
        Err(_) => ReviewOutcome::manual("Auto reviewer timed out; manual approval required"),
    }
}

fn sanitize(mut outcome: ReviewOutcome) -> ReviewOutcome {
    if outcome.reason.trim().is_empty()
        || outcome.reason.len() > 512
        || outcome.reason.chars().any(char::is_control)
        || outcome
            .model
            .as_ref()
            .is_some_and(|model| model.len() > 512 || model.chars().any(char::is_control))
    {
        outcome.approve = false;
        outcome.reason = "Auto reviewer returned an invalid decision".into();
        outcome.model = None;
    }
    outcome
}

fn eligible(action: &ProposedAction, capabilities: &[Capability]) -> bool {
    match (action, capabilities) {
        (
            ProposedAction::ExecuteCommand {
                program,
                environment,
                ..
            },
            [Capability::CommandExecute(scope)],
        ) => environment.is_empty() && scope.allows_program(program),
        _ => false,
    }
}

async fn review_context(
    pool: &SqlitePool,
    session: SessionId,
    run: RunId,
    repository: &Path,
    action: &ProposedAction,
) -> Result<Option<ReviewContext>, sqlx::Error> {
    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT l.repository_path, l.worktree_path FROM runs r JOIN workspace_leases l ON l.id = r.workspace_lease_id \
         WHERE r.id = ? AND r.session_id = ? AND l.owner_run_id = r.id AND l.state = 'active'",
    ).bind(run.to_string()).bind(session.to_string()).fetch_optional(pool).await?;
    let Some((recorded_repository, worktree)) = row else {
        return Ok(None);
    };
    if Path::new(&recorded_repository) != repository || !cwd_within(action, &worktree) {
        return Ok(None);
    }
    let mut bodies: Vec<(String,)> = sqlx::query_as(
        "SELECT CASE WHEN length(body) <= 32768 THEN body ELSE '' END FROM events WHERE session_id = ? AND json_extract(body, '$.type') = 'RunStarted' \
         AND sequence <= (SELECT sequence FROM events WHERE session_id = ? \
         AND json_extract(body, '$.type') = 'RunStarted' AND json_extract(body, '$.run_id') = ?) \
         ORDER BY sequence DESC LIMIT 9",
    ).bind(session.to_string()).bind(session.to_string()).bind(run.to_string()).fetch_all(pool).await?;
    let earlier_requests_omitted = bodies.len() > 8;
    bodies.truncate(8);
    if bodies.is_empty() || bodies.iter().map(|row| row.0.len()).sum::<usize>() > 32_768 {
        return Ok(None);
    }
    let mut user_requests = Vec::new();
    for (body,) in bodies.into_iter().rev() {
        let Ok(EventBody::RunStarted { objective, .. }) = serde_json::from_str(&body) else {
            return Ok(None);
        };
        user_requests.push(objective);
    }
    if serde_json::to_vec(action).map_or(true, |bytes| bytes.len() > 16_384) {
        return Ok(None);
    }
    Ok(Some(ReviewContext {
        user_requests,
        earlier_requests_omitted,
        repository: recorded_repository,
        worktree,
        action: action.clone(),
    }))
}

fn cwd_within(action: &ProposedAction, worktree: &str) -> bool {
    let ProposedAction::ExecuteCommand { cwd: Some(cwd), .. } = action else {
        return false;
    };
    match (std::fs::canonicalize(cwd), std::fs::canonicalize(worktree)) {
        (Ok(cwd), Ok(worktree)) => cwd.starts_with(worktree),
        _ => false,
    }
}

#[cfg(test)]
#[path = "auto_review_tests.rs"]
mod tests;
