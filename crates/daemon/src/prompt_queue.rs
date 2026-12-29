//! Server-side pending-prompt queue (Adoption 06).
//!
//! Durable queue of user prompts awaiting execution or live steering.
//! Ported from Cline's `pending-prompt-service.ts` and backed by SQLite so
//! the queue survives client reconnects and daemon restarts.

use chrono::Utc;
use codypendent_protocol::{
    AgentMode, PendingPromptView, PromptDelivery, PromptId, QueuedModel, SessionId,
};
use sqlx::{Row, SqliteConnection, SqlitePool};

/// In-memory representation of a `pending_prompts` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueEntry {
    pub id: PromptId,
    pub session_id: SessionId,
    pub position: i64,
    pub text: String,
    pub mode: AgentMode,
    pub delivery: PromptDelivery,
    pub model: Option<QueuedModel>,
    pub target_run: Option<codypendent_protocol::RunId>,
}

fn delivery_to_str(delivery: PromptDelivery) -> &'static str {
    match delivery {
        PromptDelivery::Steer => "steer",
        PromptDelivery::Queue | PromptDelivery::Unknown => "queue",
        _ => "queue",
    }
}

fn str_to_delivery(s: &str) -> PromptDelivery {
    match s {
        "steer" => PromptDelivery::Steer,
        _ => PromptDelivery::Queue,
    }
}

fn mode_to_str(mode: AgentMode) -> &'static str {
    match mode {
        AgentMode::Ask => "Ask",
        AgentMode::Explore => "Explore",
        AgentMode::Plan => "Plan",
        AgentMode::Build => "Build",
        AgentMode::Review => "Review",
        AgentMode::Unknown => "Build",
        _ => "Build",
    }
}

fn str_to_mode(s: &str) -> AgentMode {
    match s {
        "Ask" => AgentMode::Ask,
        "Explore" => AgentMode::Explore,
        "Plan" => AgentMode::Plan,
        "Build" => AgentMode::Build,
        "Review" => AgentMode::Review,
        _ => AgentMode::Build,
    }
}

/// Retrieve the full ordered queue snapshot for a session using a connection.
pub async fn snapshot(
    conn: &mut SqliteConnection,
    session_id: SessionId,
) -> anyhow::Result<Vec<PendingPromptView>> {
    let session_str = session_id.to_string();
    let rows = sqlx::query(
        "SELECT id, text, mode, delivery FROM pending_prompts \
         WHERE session_id = ? ORDER BY position ASC",
    )
    .bind(session_str)
    .fetch_all(&mut *conn)
    .await?;

    let mut views = Vec::with_capacity(rows.len());
    for row in rows {
        let id_str: String = row.get("id");
        let id = match id_str.parse::<PromptId>() {
            Ok(id) => id,
            Err(_) => continue,
        };
        let text: String = row.get("text");
        let mode_str: String = row.get("mode");
        let delivery_str: String = row.get("delivery");
        views.push(PendingPromptView {
            id,
            text,
            mode: str_to_mode(&mode_str),
            delivery: str_to_delivery(&delivery_str),
        });
    }
    Ok(views)
}

/// Retrieve the full ordered queue snapshot for a session using a pool.
pub async fn snapshot_pool(
    pool: &SqlitePool,
    session_id: SessionId,
) -> anyhow::Result<Vec<PendingPromptView>> {
    let mut conn = pool.acquire().await?;
    snapshot(&mut conn, session_id).await
}

/// A new submission gets its own prompt ID, even when two texts are identical.
/// The command transaction handles replay by idempotency key before enqueue.
pub async fn enqueue(
    tx: &mut SqliteConnection,
    session_id: SessionId,
    text: &str,
    mode: AgentMode,
    delivery: PromptDelivery,
) -> anyhow::Result<Vec<PendingPromptView>> {
    enqueue_with_model(tx, session_id, text, mode, None, delivery).await
}

pub(crate) async fn enqueue_with_model(
    tx: &mut SqliteConnection,
    session_id: SessionId,
    text: &str,
    mode: AgentMode,
    model: Option<QueuedModel>,
    delivery: PromptDelivery,
) -> anyhow::Result<Vec<PendingPromptView>> {
    enqueue_submission(tx, session_id, text, mode, model, delivery, None).await
}

pub(crate) async fn enqueue_submission(
    tx: &mut SqliteConnection,
    session_id: SessionId,
    text: &str,
    mode: AgentMode,
    model: Option<QueuedModel>,
    delivery: PromptDelivery,
    target: Option<codypendent_protocol::RunId>,
) -> anyhow::Result<Vec<PendingPromptView>> {
    let target_run = if delivery != PromptDelivery::Steer {
        None
    } else if let Some(id) = target {
        Some(id.to_string())
    } else {
        sqlx::query_scalar::<_,String>("SELECT id FROM runs WHERE session_id=? AND state NOT IN ('Completed','Failed','Cancelled') ORDER BY rowid DESC LIMIT 1")
        .bind(session_id.to_string()).fetch_optional(&mut *tx).await?
    };
    let model_json = model.as_ref().map(serde_json::to_string).transpose()?;
    let session_str = session_id.to_string();
    let mode_str = mode_to_str(mode);
    let delivery_str = delivery_to_str(delivery);

    let new_pos = if delivery == PromptDelivery::Steer {
        let min_pos: Option<i64> =
            sqlx::query_scalar("SELECT MIN(position) FROM pending_prompts WHERE session_id = ?")
                .bind(&session_str)
                .fetch_one(&mut *tx)
                .await?;
        min_pos.unwrap_or(0) - 1
    } else {
        let max_pos: Option<i64> =
            sqlx::query_scalar("SELECT MAX(position) FROM pending_prompts WHERE session_id = ?")
                .bind(&session_str)
                .fetch_one(&mut *tx)
                .await?;
        max_pos.map_or(0, |p| p + 1)
    };

    let id = PromptId::new();
    let now = Utc::now().to_rfc3339();

    sqlx::query(
            "INSERT INTO pending_prompts (id, session_id, position, text, mode, delivery, created_at, model_json, target_run) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(id.to_string())
        .bind(&session_str)
        .bind(new_pos)
        .bind(text)
        .bind(mode_str)
        .bind(delivery_str)
        .bind(&now)
        .bind(model_json)
        .bind(target_run)
        .execute(&mut *tx)
        .await?;
    snapshot(tx, session_id).await
}

/// Edit a queued prompt in place.
/// Newly-steer moves to front, formerly-steer-now-queue moves to back, otherwise keeps position.
/// Returns `None` if the prompt_id was not found.
pub async fn update(
    tx: &mut SqliteConnection,
    session_id: SessionId,
    prompt_id: PromptId,
    text: Option<&str>,
    delivery: Option<PromptDelivery>,
) -> anyhow::Result<Option<Vec<PendingPromptView>>> {
    let session_str = session_id.to_string();
    let prompt_str = prompt_id.to_string();

    let existing = sqlx::query(
        "SELECT position, text, mode, delivery FROM pending_prompts \
         WHERE id = ? AND session_id = ?",
    )
    .bind(&prompt_str)
    .bind(&session_str)
    .fetch_optional(&mut *tx)
    .await?;

    let row = match existing {
        Some(r) => r,
        None => return Ok(None),
    };

    let old_pos: i64 = row.get("position");
    let old_text: String = row.get("text");
    let old_del_str: String = row.get("delivery");
    let old_delivery = str_to_delivery(&old_del_str);

    let new_text = match text {
        Some(t) => {
            if t.trim().is_empty() {
                anyhow::bail!("prompt cannot be empty");
            }
            t
        }
        None => &old_text,
    };

    let (new_pos, new_delivery) = match delivery {
        Some(d) => {
            if d == PromptDelivery::Steer && old_delivery != PromptDelivery::Steer {
                let min_pos: Option<i64> = sqlx::query_scalar(
                    "SELECT MIN(position) FROM pending_prompts WHERE session_id = ?",
                )
                .bind(&session_str)
                .fetch_one(&mut *tx)
                .await?;
                (min_pos.unwrap_or(0) - 1, d)
            } else if d != PromptDelivery::Steer && old_delivery == PromptDelivery::Steer {
                let max_pos: Option<i64> = sqlx::query_scalar(
                    "SELECT MAX(position) FROM pending_prompts WHERE session_id = ?",
                )
                .bind(&session_str)
                .fetch_one(&mut *tx)
                .await?;
                (max_pos.map_or(0, |p| p + 1), d)
            } else {
                (old_pos, d)
            }
        }
        None => (old_pos, old_delivery),
    };

    sqlx::query(
        "UPDATE pending_prompts SET position = ?, text = ?, delivery = ? \
         WHERE id = ? AND session_id = ?",
    )
    .bind(new_pos)
    .bind(new_text)
    .bind(delivery_to_str(new_delivery))
    .bind(&prompt_str)
    .bind(&session_str)
    .execute(&mut *tx)
    .await?;

    if old_delivery != new_delivery {
        sqlx::query("UPDATE pending_prompts SET target_run=CASE WHEN delivery='steer' THEN
            (SELECT id FROM runs WHERE session_id=? AND state NOT IN ('Completed','Failed','Cancelled') ORDER BY rowid DESC LIMIT 1) END
            WHERE id=?").bind(&session_str).bind(&prompt_str).execute(&mut *tx).await?;
    }
    let snap = snapshot(tx, session_id).await?;
    Ok(Some(snap))
}

/// Promote a queued prompt to steer (moves to front).
pub async fn promote(
    tx: &mut SqliteConnection,
    session_id: SessionId,
    prompt_id: PromptId,
) -> anyhow::Result<Option<Vec<PendingPromptView>>> {
    update(tx, session_id, prompt_id, None, Some(PromptDelivery::Steer)).await
}

/// Delete a prompt from the queue. Returns `None` if not found.
pub async fn delete(
    tx: &mut SqliteConnection,
    session_id: SessionId,
    prompt_id: PromptId,
) -> anyhow::Result<Option<Vec<PendingPromptView>>> {
    let session_str = session_id.to_string();
    let prompt_str = prompt_id.to_string();

    let res = sqlx::query("DELETE FROM pending_prompts WHERE id = ? AND session_id = ?")
        .bind(&prompt_str)
        .bind(&session_str)
        .execute(&mut *tx)
        .await?;

    if res.rows_affected() == 0 {
        Ok(None)
    } else {
        let snap = snapshot(tx, session_id).await?;
        Ok(Some(snap))
    }
}

/// Pop the first `delivery == Steer` row.
pub async fn consume_steer(
    tx: &mut SqliteConnection,
    session_id: SessionId,
) -> anyhow::Result<Option<(QueueEntry, Vec<PendingPromptView>)>> {
    pop_front(tx, session_id, true).await
}

/// Pop the front row regardless of delivery.
pub async fn shift_next(
    tx: &mut SqliteConnection,
    session_id: SessionId,
) -> anyhow::Result<Option<(QueueEntry, Vec<PendingPromptView>)>> {
    pop_front(tx, session_id, false).await
}

async fn pop_front(
    tx: &mut SqliteConnection,
    session_id: SessionId,
    steer_only: bool,
) -> anyhow::Result<Option<(QueueEntry, Vec<PendingPromptView>)>> {
    let Some(entry) = peek_front(tx, session_id, steer_only).await? else {
        return Ok(None);
    };
    let remaining = delete(tx, session_id, entry.id).await?;
    Ok(remaining.map(|views| (entry, views)))
}

async fn peek_front(
    conn: &mut SqliteConnection,
    session_id: SessionId,
    steer_only: bool,
) -> anyhow::Result<Option<QueueEntry>> {
    let row = sqlx::query(
        "SELECT id, position, text, mode, delivery, model_json, target_run FROM pending_prompts \
         WHERE session_id = ? AND (NOT ? OR delivery = 'steer') \
         ORDER BY position ASC LIMIT 1",
    )
    .bind(session_id.to_string())
    .bind(steer_only)
    .fetch_optional(conn)
    .await?;

    row.map(|row| {
        let model: Option<String> = row.try_get("model_json")?;
        Ok(QueueEntry {
            id: row.try_get::<&str, _>("id")?.parse()?,
            session_id,
            position: row.try_get("position")?,
            text: row.try_get("text")?,
            mode: str_to_mode(row.try_get("mode")?),
            delivery: str_to_delivery(row.try_get("delivery")?),
            model: model.as_deref().map(serde_json::from_str).transpose()?,
            target_run: row
                .try_get::<Option<String>, _>("target_run")?
                .map(|s| s.parse())
                .transpose()?,
        })
    })
    .transpose()
}

/// Put an entry back at the front of the queue after a failed apply.
pub async fn requeue_front(
    tx: &mut SqliteConnection,
    entry: &QueueEntry,
) -> anyhow::Result<Vec<PendingPromptView>> {
    let session_str = entry.session_id.to_string();
    let min_pos: Option<i64> =
        sqlx::query_scalar("SELECT MIN(position) FROM pending_prompts WHERE session_id = ?")
            .bind(&session_str)
            .fetch_one(&mut *tx)
            .await?;
    let new_pos = min_pos.unwrap_or(0) - 1;
    let now = Utc::now().to_rfc3339();

    sqlx::query(
        "INSERT INTO pending_prompts (id, session_id, position, text, mode, delivery, created_at, model_json, target_run) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) \
         ON CONFLICT(id) DO UPDATE SET position = excluded.position",
    )
    .bind(entry.id.to_string())
    .bind(&session_str)
    .bind(new_pos)
    .bind(&entry.text)
    .bind(mode_to_str(entry.mode))
    .bind(delivery_to_str(entry.delivery))
    .bind(&now)
    .bind(entry.model.as_ref().map(serde_json::to_string).transpose()?)
    .bind(entry.target_run.map(|id|id.to_string()))
    .execute(&mut *tx)
    .await?;

    snapshot(tx, entry.session_id).await
}

/// Discard all queued prompts for a session (e.g. on run cancellation).
pub async fn clear(
    tx: &mut SqliteConnection,
    session_id: SessionId,
) -> anyhow::Result<Vec<PendingPromptView>> {
    let session_str = session_id.to_string();
    sqlx::query("DELETE FROM pending_prompts WHERE session_id = ?")
        .bind(&session_str)
        .execute(&mut *tx)
        .await?;

    Ok(Vec::new())
}

use crate::commands::{ApplyContext, CommandProcessor};
use crate::executor::{RunExecutor, RunLaunch};
use crate::principal::PeerPrincipal;
use crate::projections;
use crate::server::resolve_run_repository;
use crate::subscriptions::SubscriptionHub;
use codypendent_protocol::{
    Actor, ClientId, ClientRole, Command, CommandBody, CommandId, EventBody, RunState, SessionEvent,
};
use std::sync::Arc;

/// Watches sessions with non-empty queues and drains them per the §4 rules.
/// One task per watched session, subscribed to the SubscriptionHub; tasks
/// stop when their queue empties. `notify(session_id)` is called after every
/// queue mutation and at startup for every session with rows.
#[derive(Clone)]
pub struct PromptQueueDrainer {
    notify_tx: tokio::sync::mpsc::UnboundedSender<SessionId>,
}

impl PromptQueueDrainer {
    pub fn new(
        pool: SqlitePool,
        commands: CommandProcessor,
        subscriptions: SubscriptionHub,
        executor: Option<Arc<dyn RunExecutor>>,
        daemon_uid: u32,
    ) -> Self {
        let (notify_tx, mut notify_rx) = tokio::sync::mpsc::unbounded_channel::<SessionId>();
        let drainer_pool = pool.clone();
        let drainer_cmds = commands.clone();
        let drainer_subs = subscriptions.clone();
        let drainer_exec = executor.clone();

        tokio::spawn(async move {
            let active_sessions =
                Arc::new(tokio::sync::Mutex::new(std::collections::HashSet::new()));

            while let Some(session_id) = notify_rx.recv().await {
                let mut set = active_sessions.lock().await;
                if set.insert(session_id) {
                    let pool = drainer_pool.clone();
                    let cmds = drainer_cmds.clone();
                    let subs = drainer_subs.clone();
                    let exec = drainer_exec.clone();
                    let set_clone = active_sessions.clone();

                    tokio::spawn(async move {
                        let mut sub_rx = subs.subscribe(session_id);
                        // Consecutive drain failures, driving the retry backoff
                        // below. Reset by any drain that gets through.
                        let mut failures: u32 = 0;
                        loop {
                            let drain_res = drain_prompt_queue_once(
                                &pool,
                                &cmds,
                                &subs,
                                exec.as_ref(),
                                daemon_uid,
                                session_id,
                            )
                            .await;

                            if let Err(e) = drain_res {
                                failures = failures.saturating_add(1);
                                tracing::warn!(session_id = %session_id, error = %e, attempt = failures, "prompt queue drain error; retrying");
                            } else {
                                failures = 0;
                            }

                            // Synchronise the last empty check with notify() admission.
                            // A new enqueue can either wake this watcher or create a new
                            // one, never land between the empty check and unregister.
                            match snapshot_pool(&pool, session_id).await {
                                Ok(prompts) if prompts.is_empty() => {
                                    let mut active = set_clone.lock().await;
                                    match snapshot_pool(&pool, session_id).await {
                                        Ok(prompts) if prompts.is_empty() => {
                                            active.remove(&session_id);
                                            return;
                                        }
                                        Ok(_) => continue,
                                        Err(_) => failures = failures.saturating_add(1),
                                    }
                                }
                                Err(_) => failures = failures.saturating_add(1),
                                _ => {}
                            }

                            // A drain that FAILED has no event coming to wake it
                            // up: the queue is not empty, nothing new will be
                            // published for a session whose run is already
                            // terminal, and the only other trigger — `notify` —
                            // fires on queue mutations that are not happening.
                            // The task therefore parked on `sub_rx.recv()`
                            // FOREVER and the queued prompt sat there until the
                            // daemon restarted. A transient store failure (a
                            // concurrent writer taking the write lock; the
                            // deferred transaction below upgrading to a write and
                            // losing its snapshot) is exactly the case that hit
                            // this. Retry on a timer, backing off so a durably
                            // wedged store is not hammered.
                            let retry_in = (failures > 0).then(|| drain_retry_backoff(failures));

                            tokio::select! {
                                // Bounded retry for a failed drain; disabled
                                // entirely while drains are succeeding, so a
                                // healthy queue still waits purely on events.
                                () = tokio::time::sleep(retry_in.unwrap_or_default()), if retry_in.is_some() => {
                                    continue;
                                }
                                ev = sub_rx.recv() => {
                                    match ev {
                                        Ok(event) => {
                                            if let EventBody::RunStateChanged { state, .. } =
                                                &event.body
                                            {
                                                match *state {
                                                    // A run reaching a terminal
                                                    // state frees the session:
                                                    // re-drain so the next queued
                                                    // prompt starts. This MUST
                                                    // include `Failed` — it used to
                                                    // `break` here, so every prompt
                                                    // queued behind a run that
                                                    // happened to fail sat
                                                    // unexecuted until the user
                                                    // touched the queue or the
                                                    // daemon restarted.
                                                    RunState::Completed
                                                    | RunState::Failed => continue,
                                                    // Queue clearing already committed with cancellation.
                                                    RunState::Cancelled => continue,
                                                    _ => {}
                                                }
                                            }
                                        }
                                        // We fell behind the broadcast and may have
                                        // missed the run's terminal transition.
                                        // Re-sync by re-draining rather than dying:
                                        // `drain_prompt_queue_once` re-reads the
                                        // projection, so a run that finished while
                                        // we lagged still releases its queued
                                        // prompts.
                                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                                            continue;
                                        }
                                        // The session's fan-out is gone; nothing
                                        // more will ever arrive.
                                        Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                                            break;
                                        }
                                    }
                                }
                            }
                        }

                        set_clone.lock().await.remove(&session_id);
                    });
                }
            }
        });

        Self { notify_tx }
    }

    pub fn notify(&self, session_id: SessionId) {
        let _ = self.notify_tx.send(session_id);
    }
}

/// The first retry delay after a failed drain, doubling per consecutive failure
/// up to [`DRAIN_RETRY_MAX_BACKOFF`].
const DRAIN_RETRY_BASE_BACKOFF: std::time::Duration = std::time::Duration::from_millis(250);

/// The ceiling on the retry delay: a store that is durably wedged is retried
/// twice a minute rather than hammered, and a queued prompt still moves within
/// half a minute of the store recovering — never "not until restart".
const DRAIN_RETRY_MAX_BACKOFF: std::time::Duration = std::time::Duration::from_secs(30);

/// Exponential backoff for the drainer's retry timer: 250ms, 500ms, 1s, ...
/// capped at [`DRAIN_RETRY_MAX_BACKOFF`]. `failures` is the count of consecutive
/// failed drains (>= 1 whenever a retry is armed).
fn drain_retry_backoff(failures: u32) -> std::time::Duration {
    let shift = failures.saturating_sub(1).min(16);
    DRAIN_RETRY_BASE_BACKOFF
        .saturating_mul(1_u32 << shift)
        .min(DRAIN_RETRY_MAX_BACKOFF)
}

pub async fn drain_prompt_queue_once(
    pool: &SqlitePool,
    commands: &CommandProcessor,
    subscriptions: &SubscriptionHub,
    executor: Option<&Arc<dyn RunExecutor>>,
    daemon_uid: u32,
    session_id: SessionId,
) -> anyhow::Result<()> {
    let projection = projections::session_projection(pool, session_id).await?;
    if !projection.active_runs.is_empty() {
        // Active native loops pull from the durable queue themselves. An ACP
        // run leaves steering alone until it becomes a normal follow-up.
        return Ok(());
    }
    let Some(front) = peek_front(&mut *pool.acquire().await?, session_id, false).await? else {
        return Ok(());
    };
    let (cmd, provenance) = queued_run(pool, &front).await?;
    let ctx = ApplyContext {
        client_id: ClientId::new(),
        role: ClientRole::Contributor,
        principal: PeerPrincipal::from_uid(daemon_uid),
    };
    // Persist the run before deletion. A crash between these steps replays the same key.
    let outcome = commands
        .apply(pool, ctx, cmd)
        .await
        .map_err(|err| anyhow::anyhow!("could not apply queued prompt: {err:?}"))?;
    let mut tx = pool.begin().await?;
    if let Some(prompts) = delete(&mut tx, session_id, front.id).await? {
        publish_queue_event(
            tx,
            subscriptions,
            session_id,
            EventBody::PendingPromptsChanged { prompts },
        )
        .await?;
    } else {
        tx.rollback().await?;
    }

    if let (true, Some(run_id), Some(exec)) = (outcome.newly_applied, outcome.created_run, executor)
    {
        exec.spawn_run(RunLaunch {
            session_id,
            run_id,
            objective: front.text,
            mode: front.mode,
            repository: resolve_run_repository(provenance.repository.as_deref()),
            model: provenance.model,
            prior: Vec::new(),
        });
    }
    Ok(())
}

async fn queued_run(
    pool: &SqlitePool,
    front: &QueueEntry,
) -> anyhow::Result<(Command, crate::commands::SessionRunProvenance)> {
    let session_id = front.session_id;
    let mut provenance = crate::commands::session_run_provenance(pool, session_id).await?;
    let body = match &front.model {
        None => CommandBody::SubmitUserInput {
            session_id,
            text: front.text.clone(),
            mode: front.mode,
            model: None,
            envelope: None,
        },
        Some(selection) => {
            provenance.model = match selection {
                QueuedModel::Pinned(id) => Some(id.clone()),
                QueuedModel::Automatic => None,
            };
            // StartRun can clear a prior pin. SubmitUserInput with no model inherits it.
            CommandBody::StartRun {
                session_id,
                objective: front.text.clone(),
                mode: front.mode,
                repository: provenance.repository.clone(),
                model: provenance.model.clone(),
            }
        }
    };
    let cmd = Command {
        command_id: CommandId::new(),
        idempotency_key: format!("prompt-queue:{}", front.id),
        expected_revision: None,
        body,
    };
    Ok((cmd, provenance))
}

/// The loop invokes this at a safe point. Dequeue and append the authoritative
/// transcript record together. A crash can leave either a pending prompt or a
/// replayable user turn, never just an unacknowledged in-memory channel send.
pub async fn apply_steering(
    pool: &SqlitePool,
    session_id: SessionId,
    run_id: codypendent_protocol::RunId,
) -> anyhow::Result<Vec<SessionEvent>> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    if !matches!(
        projections::load_run_state(&mut *tx, run_id).await?,
        Some(RunState::Running)
    ) {
        return Ok(vec![]);
    }
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT id,text FROM pending_prompts WHERE session_id=? AND delivery='steer'
         AND (target_run IS NULL OR target_run=?) AND EXISTS (
             SELECT 1 FROM runs WHERE id=? AND session_id=pending_prompts.session_id
         ) ORDER BY position, id",
    )
    .bind(session_id.to_string())
    .bind(run_id.to_string())
    .bind(run_id.to_string())
    .fetch_all(&mut *tx)
    .await?;
    if rows.is_empty() {
        return Ok(vec![]);
    }
    let mut bodies = Vec::new();
    for (id, text) in rows {
        sqlx::query("DELETE FROM pending_prompts WHERE id=?")
            .bind(&id)
            .execute(&mut *tx)
            .await?;
        bodies.push(EventBody::SteeringApplied {
            run_id,
            prompt_id: Some(id.parse()?),
            text: Some(text),
        });
    }
    bodies.push(EventBody::PendingPromptsChanged {
        prompts: snapshot(&mut tx, session_id).await?,
    });
    let mut events = Vec::new();
    for body in bodies {
        let seq = crate::commands::next_sequence(&mut *tx, session_id).await?;
        let occurred_at = Utc::now();
        crate::commands::append_event(
            &mut tx,
            session_id,
            seq,
            &Actor::System,
            &body,
            &occurred_at.to_rfc3339(),
            None,
        )
        .await?;
        events.push(SessionEvent {
            sequence: seq.try_into()?,
            occurred_at,
            causation_id: None,
            correlation_id: None,
            actor: Actor::System,
            body,
        });
    }
    tx.commit().await?;
    Ok(events)
}

async fn publish_queue_event(
    mut tx: sqlx::Transaction<'_, sqlx::Sqlite>,
    subscriptions: &SubscriptionHub,
    session_id: SessionId,
    body: EventBody,
) -> anyhow::Result<()> {
    let seq = crate::commands::next_sequence(&mut *tx, session_id).await?;
    let occurred_at = Utc::now();
    let actor = Actor::System;
    crate::commands::append_event(
        &mut tx,
        session_id,
        seq,
        &actor,
        &body,
        &occurred_at.to_rfc3339(),
        None,
    )
    .await?;
    tx.commit().await?;
    subscriptions.publish(
        session_id,
        SessionEvent {
            sequence: u64::try_from(seq)?,
            occurred_at,
            causation_id: None,
            correlation_id: None,
            actor,
            body,
        },
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    async fn test_pool(dir: &Path) -> SqlitePool {
        crate::db::open_database(&dir.join("test.db"))
            .await
            .expect("open database")
    }

    /// A drain that FAILS must be retried on a timer.
    ///
    /// The drainer's wait had exactly one wake-up: an event on the session's
    /// subscription. A failed drain leaves the queue non-empty with nothing
    /// coming — no run is live to publish a state change, and `notify` only
    /// fires on queue mutations that are not happening — so the task parked
    /// forever and the queued prompt sat unexecuted until the daemon restarted.
    ///
    /// The failure is injected through the projection the drain reads first: a
    /// non-terminal run row whose id is not a UUID makes `session_projection`
    /// error. Marking that row terminal (nothing else changes, and NO event is
    /// published) clears the fault — so the only thing that can drain the prompt
    /// afterwards is the retry timer. Removing the timer branch hangs this test
    /// until it fails on the poll below.
    #[tokio::test]
    async fn a_failed_drain_is_retried_and_does_not_strand_the_queue() {
        let tmp = tempfile::tempdir().unwrap();
        let pool = test_pool(tmp.path()).await;
        let session_id = SessionId::new();
        crate::ledger::create_session(&pool, session_id, "Test Session")
            .await
            .unwrap();

        // The injected fault: a live run this build cannot parse.
        sqlx::query(
            "INSERT INTO runs (id, session_id, objective, state, mode, model_policy, budget_json) \
             VALUES ('not-a-uuid', ?, 'o', 'Running', 'build', 'default', '{}')",
        )
        .bind(session_id.to_string())
        .execute(&pool)
        .await
        .unwrap();

        let mut tx = pool.begin().await.unwrap();
        enqueue(
            &mut tx,
            session_id,
            "queued while the store was unhappy",
            AgentMode::Build,
            PromptDelivery::Queue,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();

        let subscriptions = SubscriptionHub::new();
        let commands = CommandProcessor::new(
            subscriptions.clone(),
            crate::approvals::ApprovalBroker::new(),
            crate::questions::QuestionBroker::new(),
        );
        let drainer = PromptQueueDrainer::new(
            pool.clone(),
            commands,
            subscriptions,
            None,
            daemon_uid_for_test(),
        );
        drainer.notify(session_id);

        // The first drain certainly fails: the fault was in place before the
        // drainer existed.
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        assert_eq!(
            snapshot_pool(&pool, session_id).await.unwrap().len(),
            1,
            "the prompt is still queued while the drain keeps failing"
        );

        // Clear the fault WITHOUT publishing anything: the retry timer is now the
        // only path that can drain the queue.
        sqlx::query("UPDATE runs SET state = 'Completed' WHERE id = 'not-a-uuid'")
            .execute(&pool)
            .await
            .unwrap();

        let mut drained = false;
        for _ in 0..200 {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            if snapshot_pool(&pool, session_id).await.unwrap().is_empty() {
                drained = true;
                break;
            }
        }
        assert!(
            drained,
            "the queued prompt was stranded: a failed drain never retried"
        );
    }

    /// The retry backoff doubles and is capped — a wedged store is retried
    /// twice a minute, never hammered, and never given up on.
    #[test]
    fn drain_retry_backoff_doubles_up_to_the_cap() {
        assert_eq!(drain_retry_backoff(1), DRAIN_RETRY_BASE_BACKOFF);
        assert_eq!(drain_retry_backoff(2), DRAIN_RETRY_BASE_BACKOFF * 2);
        assert_eq!(drain_retry_backoff(3), DRAIN_RETRY_BASE_BACKOFF * 4);
        assert_eq!(drain_retry_backoff(60), DRAIN_RETRY_MAX_BACKOFF);
        assert_eq!(drain_retry_backoff(u32::MAX), DRAIN_RETRY_MAX_BACKOFF);
    }

    /// The uid the drainer applies its commands as — the daemon's own, which in
    /// a test is whatever the harness runs as.
    fn daemon_uid_for_test() -> u32 {
        0
    }

    #[tokio::test]
    async fn enqueue_preserves_deliberate_repeats_and_steer_goes_front() {
        let tmp = tempfile::tempdir().unwrap();
        let pool = test_pool(tmp.path()).await;
        let session_id = SessionId::new();

        crate::ledger::create_session(&pool, session_id, "Test Session")
            .await
            .unwrap();

        let mut tx = pool.begin().await.unwrap();

        // Queue A
        let s1 = enqueue(
            &mut tx,
            session_id,
            "Prompt A",
            AgentMode::Build,
            PromptDelivery::Queue,
        )
        .await
        .unwrap();
        assert_eq!(s1.len(), 1);
        assert_eq!(s1[0].text, "Prompt A");
        assert_eq!(s1[0].delivery, PromptDelivery::Queue);

        // Queue B
        let s2 = enqueue(
            &mut tx,
            session_id,
            "Prompt B",
            AgentMode::Build,
            PromptDelivery::Queue,
        )
        .await
        .unwrap();
        assert_eq!(s2.len(), 2);
        assert_eq!(s2[0].text, "Prompt A");
        assert_eq!(s2[1].text, "Prompt B");

        // Steer C -> goes to front
        let s3 = enqueue(
            &mut tx,
            session_id,
            "Prompt C",
            AgentMode::Explore,
            PromptDelivery::Steer,
        )
        .await
        .unwrap();
        assert_eq!(s3.len(), 3);
        assert_eq!(s3[0].text, "Prompt C");
        assert_eq!(s3[0].delivery, PromptDelivery::Steer);
        assert_eq!(s3[1].text, "Prompt A");
        assert_eq!(s3[2].text, "Prompt B");

        // Re-queue B with Steer. The original stays at the back.
        let s4 = enqueue(
            &mut tx,
            session_id,
            "Prompt B",
            AgentMode::Plan,
            PromptDelivery::Steer,
        )
        .await
        .unwrap();
        assert_eq!(s4.len(), 4);
        assert_ne!(s4[0].id, s4[3].id);
        assert_eq!(s4[3], s2[1]);
        assert_eq!(s4[0].text, "Prompt B");
        assert_eq!(s4[0].delivery, PromptDelivery::Steer);
        assert_eq!(s4[1].text, "Prompt C");
        assert_eq!(s4[2].text, "Prompt A");

        tx.commit().await.unwrap();
    }

    #[tokio::test]
    async fn update_repositions_on_delivery_change() {
        let tmp = tempfile::tempdir().unwrap();
        let pool = test_pool(tmp.path()).await;
        let session_id = SessionId::new();

        crate::ledger::create_session(&pool, session_id, "Test Session")
            .await
            .unwrap();

        let mut tx = pool.begin().await.unwrap();

        let _s1 = enqueue(
            &mut tx,
            session_id,
            "Prompt 1",
            AgentMode::Build,
            PromptDelivery::Queue,
        )
        .await
        .unwrap();
        let s2 = enqueue(
            &mut tx,
            session_id,
            "Prompt 2",
            AgentMode::Build,
            PromptDelivery::Queue,
        )
        .await
        .unwrap();

        let id2 = s2[1].id;

        // Promote Prompt 2 to Steer -> moves to front
        let u1 = promote(&mut tx, session_id, id2).await.unwrap().unwrap();
        assert_eq!(u1.len(), 2);
        assert_eq!(u1[0].id, id2);
        assert_eq!(u1[0].text, "Prompt 2");
        assert_eq!(u1[0].delivery, PromptDelivery::Steer);
        assert_eq!(u1[1].text, "Prompt 1");

        // Demote Prompt 2 back to Queue -> moves to back
        let u2 = update(&mut tx, session_id, id2, None, Some(PromptDelivery::Queue))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(u2.len(), 2);
        assert_eq!(u2[0].text, "Prompt 1");
        assert_eq!(u2[1].id, id2);
        assert_eq!(u2[1].text, "Prompt 2");
        assert_eq!(u2[1].delivery, PromptDelivery::Queue);

        // Edit text only -> keeps position
        let u3 = update(&mut tx, session_id, id2, Some("Prompt 2 Edited"), None)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(u3.len(), 2);
        assert_eq!(u3[0].text, "Prompt 1");
        assert_eq!(u3[1].text, "Prompt 2 Edited");

        // Update to blank is refused
        assert!(update(&mut tx, session_id, id2, Some("   "), None)
            .await
            .is_err());

        tx.commit().await.unwrap();
    }

    #[tokio::test]
    async fn consume_steer_and_shift_next_and_requeue_front() {
        let tmp = tempfile::tempdir().unwrap();
        let pool = test_pool(tmp.path()).await;
        let session_id = SessionId::new();

        crate::ledger::create_session(&pool, session_id, "Test Session")
            .await
            .unwrap();

        let mut tx = pool.begin().await.unwrap();

        enqueue_with_model(
            &mut tx,
            session_id,
            "Queue 1",
            AgentMode::Build,
            Some(QueuedModel::Automatic),
            PromptDelivery::Queue,
        )
        .await
        .unwrap();
        enqueue(
            &mut tx,
            session_id,
            "Steer 2",
            AgentMode::Build,
            PromptDelivery::Steer,
        )
        .await
        .unwrap();
        enqueue(
            &mut tx,
            session_id,
            "Queue 3",
            AgentMode::Build,
            PromptDelivery::Queue,
        )
        .await
        .unwrap();

        // consume_steer pops Steer 2
        let (steer_entry, after_steer) = consume_steer(&mut tx, session_id).await.unwrap().unwrap();
        assert_eq!(steer_entry.text, "Steer 2");
        assert_eq!(after_steer.len(), 2);
        assert_eq!(after_steer[0].text, "Queue 1");
        assert_eq!(after_steer[1].text, "Queue 3");

        // No more steer entries
        assert!(consume_steer(&mut tx, session_id).await.unwrap().is_none());

        // shift_next pops Queue 1
        let (next_entry, after_shift) = shift_next(&mut tx, session_id).await.unwrap().unwrap();
        assert_eq!(next_entry.text, "Queue 1");
        assert_eq!(after_shift.len(), 1);
        assert_eq!(after_shift[0].text, "Queue 3");

        // requeue_front puts Queue 1 back at the front
        let after_requeue = requeue_front(&mut tx, &next_entry).await.unwrap();
        assert_eq!(after_requeue.len(), 2);
        assert_eq!(after_requeue[0].text, "Queue 1");
        assert_eq!(after_requeue[1].text, "Queue 3");
        let front = peek_front(&mut tx, session_id, false)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(front.model, Some(QueuedModel::Automatic));

        // clear empties queue
        let cleared = clear(&mut tx, session_id).await.unwrap();
        assert!(cleared.is_empty());
        assert!(shift_next(&mut tx, session_id).await.unwrap().is_none());

        tx.commit().await.unwrap();
    }

    /// A `RunExecutor` that records every `steer_run` call and returns a fixed
    /// result, so a test can assert delivery happened at-most-once.
    #[derive(Default)]
    struct RecordingExecutor {
        launches: std::sync::Mutex<Vec<RunLaunch>>,
        steers: std::sync::Mutex<Vec<(codypendent_protocol::RunId, String)>>,
        steer_returns: bool,
    }

    impl RunExecutor for RecordingExecutor {
        fn spawn_run(&self, launch: RunLaunch) {
            self.launches.lock().unwrap().push(launch);
        }
        fn steer_run(&self, run_id: codypendent_protocol::RunId, text: String) -> bool {
            self.steers.lock().unwrap().push((run_id, text));
            self.steer_returns
        }
    }

    #[tokio::test]
    async fn queued_model_survives_reopen_and_matches_the_run_ledger() {
        use codypendent_protocol::ModelId;
        let tmp = tempfile::tempdir().unwrap();
        let pool = test_pool(tmp.path()).await;
        let session_id = SessionId::new();
        crate::ledger::create_session(&pool, session_id, "queue")
            .await
            .unwrap();
        let commands = CommandProcessor::default();
        let ctx = ApplyContext {
            client_id: ClientId::new(),
            role: ClientRole::Contributor,
            principal: PeerPrincipal::from_uid(1000),
        };
        let command = |body| Command {
            command_id: CommandId::new(),
            idempotency_key: CommandId::new().to_string(),
            expected_revision: None,
            body,
        };
        let hosted = ModelId(codypendent_protocol::HOSTED_AUTO_MODEL_ID.into());
        let critique = ModelId(codypendent_protocol::HOSTED_CRITIQUE_MODEL_ID.into());
        let local = ModelId("local".into());
        let repo = tmp.path().to_string_lossy().into_owned();
        let start = command(CommandBody::StartRun {
            session_id,
            objective: "first".into(),
            mode: AgentMode::Build,
            repository: Some(repo.clone()),
            model: Some(hosted.clone()),
        });
        commands.apply(&pool, ctx.clone(), start).await.unwrap();
        for (text, model) in [
            ("legacy", None),
            ("switch", Some(QueuedModel::Pinned(hosted.clone()))),
            ("switch", Some(QueuedModel::Pinned(local.clone()))),
            ("critique", Some(QueuedModel::Pinned(critique.clone()))),
            ("automatic", Some(QueuedModel::Automatic)),
        ] {
            let next = command(CommandBody::QueuePrompt {
                session_id,
                text: text.into(),
                mode: AgentMode::Ask,
                model,
                delivery: PromptDelivery::Queue,
            });
            commands.apply(&pool, ctx.clone(), next).await.unwrap();
        }
        pool.close().await;
        let pool = test_pool(tmp.path()).await;
        let recorder = Arc::new(RecordingExecutor::default());
        let exec: Arc<dyn RunExecutor> = recorder.clone();
        for (text, expected) in [
            ("legacy", Some(hosted.clone())),
            ("switch", Some(hosted)),
            ("switch", Some(local)),
            ("critique", Some(critique)),
            ("automatic", None),
        ] {
            sqlx::query("UPDATE runs SET state = 'Completed'")
                .execute(&pool)
                .await
                .unwrap();
            drain_prompt_queue_once(
                &pool,
                &commands,
                commands.subscriptions(),
                Some(&exec),
                1000,
                session_id,
            )
            .await
            .unwrap();
            let launch = recorder.launches.lock().unwrap().pop().unwrap();
            assert_eq!(launch.objective, text);
            assert_eq!(launch.mode, AgentMode::Ask);
            assert_eq!(launch.model, expected);
            assert_eq!(launch.repository, tmp.path());
            let origin = crate::commands::run_launch_provenance(&pool, launch.run_id, session_id)
                .await
                .unwrap();
            assert_eq!(origin.model, expected);
            assert_eq!(origin.repository.as_ref(), Some(&repo));
            sqlx::query("UPDATE runs SET state = 'Failed' WHERE id = ?")
                .bind(launch.run_id.to_string())
                .execute(&pool)
                .await
                .unwrap();
            let retry =
                crate::commands::run_retry_defaults(&pool, launch.run_id, session_id, &repo)
                    .await
                    .unwrap();
            assert_eq!(retry, (AgentMode::Ask, expected));
        }
        assert!(snapshot_pool(&pool, session_id).await.unwrap().is_empty());
    }

    async fn seed_running_run(
        pool: &SqlitePool,
        session_id: SessionId,
    ) -> codypendent_protocol::RunId {
        let run_id = codypendent_protocol::RunId::new();
        sqlx::query(
            "INSERT INTO runs (id, session_id, objective, state, mode, model_policy, budget_json) \
             VALUES (?, ?, ?, 'Running', 'Build', 'hosted-default', '{}')",
        )
        .bind(run_id.to_string())
        .bind(session_id.to_string())
        .bind("obj")
        .execute(pool)
        .await
        .unwrap();
        run_id
    }

    #[tokio::test]
    async fn steering_waits_for_loop_ack_and_replays_once() {
        let tmp = tempfile::tempdir().unwrap();
        let pool = test_pool(tmp.path()).await;
        let session_id = SessionId::new();
        crate::ledger::create_session(&pool, session_id, "S")
            .await
            .unwrap();
        let run_id = seed_running_run(&pool, session_id).await;

        let mut tx = pool.begin().await.unwrap();
        enqueue(
            &mut tx,
            session_id,
            "steer this",
            AgentMode::Build,
            PromptDelivery::Steer,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();

        let commands = CommandProcessor::default();
        let subs = commands.subscriptions().clone();
        let recorder = Arc::new(RecordingExecutor {
            steer_returns: true,
            ..Default::default()
        });
        let exec: Arc<dyn RunExecutor> = recorder.clone();

        drain_prompt_queue_once(&pool, &commands, &subs, Some(&exec), 1000, session_id)
            .await
            .unwrap();

        assert_eq!(snapshot_pool(&pool, session_id).await.unwrap().len(), 1);
        assert!(recorder.steers.lock().unwrap().is_empty());
        let events = apply_steering(&pool, session_id, run_id).await.unwrap();
        assert!(
            matches!(&events[0].body, EventBody::SteeringApplied {text:Some(text),prompt_id:Some(_),..} if text=="steer this")
        );
        assert!(snapshot_pool(&pool, session_id).await.unwrap().is_empty());
        assert!(apply_steering(&pool, session_id, run_id)
            .await
            .unwrap()
            .is_empty());
    }

    /// F4: the queued prompt is applied as a `SubmitUserInput` (and durably
    /// recorded) BEFORE it leaves the queue, so a crash between apply and removal
    /// never loses it — it is recoverable (still queued AND recorded), and a
    /// recovery drain reconciles it idempotently without a duplicate run.
    #[tokio::test]
    async fn queued_prompt_is_recorded_before_removal_and_reconciles_idempotently() {
        let tmp = tempfile::tempdir().unwrap();
        let pool = test_pool(tmp.path()).await;
        let session_id = SessionId::new();
        crate::ledger::create_session(&pool, session_id, "S")
            .await
            .unwrap();

        let mut tx = pool.begin().await.unwrap();
        let snap = enqueue(
            &mut tx,
            session_id,
            "do the thing",
            AgentMode::Build,
            PromptDelivery::Queue,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        let prompt_id = snap[0].id;

        let commands = CommandProcessor::default();
        let subs = commands.subscriptions().clone();

        // Simulate the drain applying the SubmitUserInput and then CRASHING before
        // the prompt is removed: apply the command with the prompt's idempotency
        // key directly, and leave the prompt in the queue.
        let cmd = Command {
            command_id: CommandId::new(),
            idempotency_key: format!("prompt-queue:{prompt_id}"),
            expected_revision: None,
            body: CommandBody::SubmitUserInput {
                session_id,
                text: "do the thing".to_string(),
                mode: AgentMode::Build,
                model: None,
                envelope: None,
            },
        };
        let ctx = ApplyContext {
            client_id: ClientId::new(),
            role: ClientRole::Contributor,
            principal: PeerPrincipal::from_uid(1000),
        };
        let outcome = commands.apply(&pool, ctx, cmd).await.unwrap();
        let run_id = outcome.created_run.expect("run created");

        // Recoverable: the prompt is STILL queued AND the command is recorded —
        // never neither.
        let still = snapshot_pool(&pool, session_id).await.unwrap();
        assert_eq!(still.len(), 1);
        assert_eq!(still[0].id, prompt_id);
        let (status,): (String,) =
            sqlx::query_as("SELECT status FROM commands WHERE idempotency_key = ?")
                .bind(format!("prompt-queue:{prompt_id}"))
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(status, "applied");

        // Model the launched run having finished after restart so the drainer's
        // no-active-run branch reconciles the still-queued prompt.
        sqlx::query("UPDATE runs SET state = 'Completed' WHERE id = ?")
            .bind(run_id.to_string())
            .execute(&pool)
            .await
            .unwrap();

        // Recovery drain: idempotent re-apply (SAME run) + completes the removal.
        drain_prompt_queue_once(&pool, &commands, &subs, None, 1000, session_id)
            .await
            .unwrap();

        assert!(
            snapshot_pool(&pool, session_id).await.unwrap().is_empty(),
            "prompt removed after reconciliation"
        );
        let (runs,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM runs WHERE session_id = ?")
            .bind(session_id.to_string())
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(runs, 1, "reconciliation must not create a duplicate run");
    }
}
