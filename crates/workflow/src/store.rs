//! Durable workflow execution storage (STEP 5.2): runs, node records, and
//! checkpoints.
//!
//! A [`WorkflowStore`] persists a compiled workflow as a *run* (the graph's
//! signature, inputs, and lifecycle state) plus a *node record* per step (state,
//! attempt count, cost, and start/end times — the node-level provenance the TUI
//! graph view surfaces). [`WorkflowStore::resume`] rebuilds after a restart:
//! it **refuses a changed graph signature** and otherwise reports the first
//! incomplete node so execution continues exactly once from where it stopped.
//! [`WorkflowStore::retry_from_node`] re-drives a chosen node and everything
//! downstream of it, resetting them to `Pending` so a resume picks up from there.
//!
//! The store is daemon-agnostic — it operates on a SQLite pool (see
//! [`crate::db`]) — so its recovery and idempotency semantics are testable
//! without the daemon; the daemon wires it into workflow startup recovery.

use std::collections::{BTreeSet, HashSet, VecDeque};

use chrono::Utc;
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use crate::compile::CompiledWorkflow;

/// Server-attested metadata committed with an idempotent workflow run.
#[derive(Debug, Clone, Copy)]
pub struct WorkflowRunAttribution<'a> {
    pub manifest: Option<&'a str>,
    pub repository: Option<&'a str>,
    pub owner_uid: u32,
}

#[derive(Debug, Clone, Copy)]
struct IdempotentRunContext<'a> {
    manifest: Option<&'a str>,
    repository: Option<&'a str>,
    owner_uid: Option<u32>,
}

/// An error from the workflow store.
#[derive(Debug, thiserror::Error)]
pub enum WorkflowStoreError {
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Serde(#[from] serde_json::Error),
    /// No workflow run (or node) with the given id.
    #[error("no such workflow run: {0}")]
    NotFound(String),
    /// A stored row could not be decoded (should never happen; the store wrote it).
    #[error("corrupt workflow row: {0}")]
    Corrupt(String),
    /// Resume refused: the compiled graph differs from the one the run started on.
    #[error("workflow graph changed since the run started (expected {expected}, found {found})")]
    GraphSignatureChanged { expected: String, found: String },
    /// An idempotency key already started a run from a **different** compiled
    /// workflow (P5-D2). The bare key is not sufficient proof of "the same
    /// request": a client must not reuse a key across distinct manifests, so
    /// this is a rejection, never a silent success pointing at the first run.
    #[error(
        "idempotency key {key} already started a different workflow request \
         (expected signature {expected}, found {found})"
    )]
    IdempotencyKeyReused {
        key: String,
        expected: String,
        found: String,
    },
    /// The same idempotency key was presented by a different authenticated
    /// principal. Do not disclose either principal identifier in the error.
    #[error("idempotency key {key} belongs to a different workflow owner")]
    IdempotencyOwnerMismatch { key: String },
}

/// The lifecycle state of a workflow run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkflowRunState {
    Pending,
    Running,
    Paused,
    Completed,
    Failed,
    Cancelled,
}

impl WorkflowRunState {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            WorkflowRunState::Pending => "pending",
            WorkflowRunState::Running => "running",
            WorkflowRunState::Paused => "paused",
            WorkflowRunState::Completed => "completed",
            WorkflowRunState::Failed => "failed",
            WorkflowRunState::Cancelled => "cancelled",
        }
    }

    /// Whether the run has reached a terminal state — completed, failed, or
    /// cancelled — from which no further driving happens. A driver skips a
    /// terminal run, so a stray drive request (e.g. a duplicate `StartWorkflow`
    /// resolving to a finished run) is a clean no-op.
    #[must_use]
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            WorkflowRunState::Completed | WorkflowRunState::Failed | WorkflowRunState::Cancelled
        )
    }

    fn parse(s: &str) -> Result<Self, WorkflowStoreError> {
        Ok(match s {
            "pending" => WorkflowRunState::Pending,
            "running" => WorkflowRunState::Running,
            "paused" => WorkflowRunState::Paused,
            "completed" => WorkflowRunState::Completed,
            "failed" => WorkflowRunState::Failed,
            "cancelled" => WorkflowRunState::Cancelled,
            other => return Err(WorkflowStoreError::Corrupt(format!("run state {other}"))),
        })
    }
}

/// The lifecycle state of a single workflow node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeState {
    Pending,
    Running,
    WaitingApproval,
    Blocked,
    Completed,
    Failed,
    Skipped,
}

impl NodeState {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            NodeState::Pending => "pending",
            NodeState::Running => "running",
            NodeState::WaitingApproval => "waiting_approval",
            NodeState::Blocked => "blocked",
            NodeState::Completed => "completed",
            NodeState::Failed => "failed",
            NodeState::Skipped => "skipped",
        }
    }

    /// Whether the node has finished (no further work): completed, failed, or
    /// skipped. Resume continues from the first non-terminal node.
    #[must_use]
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            NodeState::Completed | NodeState::Failed | NodeState::Skipped
        )
    }

    fn parse(s: &str) -> Result<Self, WorkflowStoreError> {
        Ok(match s {
            "pending" => NodeState::Pending,
            "running" => NodeState::Running,
            "waiting_approval" => NodeState::WaitingApproval,
            "blocked" => NodeState::Blocked,
            "completed" => NodeState::Completed,
            "failed" => NodeState::Failed,
            "skipped" => NodeState::Skipped,
            other => return Err(WorkflowStoreError::Corrupt(format!("node state {other}"))),
        })
    }
}

/// A durable workflow run row.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkflowRunRecord {
    pub id: String,
    pub workflow_id: String,
    pub workflow_version: u32,
    pub graph_signature: String,
    pub run_id: Option<String>,
    pub inputs: Value,
    pub state: WorkflowRunState,
}

/// An accepted request used to reconcile a lost workflow-start acknowledgement.
/// Internal only: the stored manifest never travels in discovery or a receipt.
pub struct AcceptedWorkflowRequest {
    pub id: String,
    pub workflow_id: String,
    pub inputs: Value,
    pub repository: Option<String>,
    pub manifest: Option<String>,
}

/// A durable workflow node row.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkflowNodeRecord {
    pub node_id: String,
    pub state: NodeState,
    pub agent_run_id: Option<String>,
    pub attempt: u32,
    pub topo_order: usize,
    pub cost: Option<Value>,
    /// The latest failure or budget-block reason (P5-D4, migration 0013), or
    /// `None` when the node's latest state is a success or it never failed. A
    /// client surfaces this in the node detail so a `failed`/`blocked` node
    /// explains itself.
    pub error: Option<String>,
}

/// A run plus its node records, in topological order.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkflowRunSnapshot {
    pub run: WorkflowRunRecord,
    pub nodes: Vec<WorkflowNodeRecord>,
}

/// A recorded checkpoint (its content artifact is referenced, not inlined).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkpoint {
    pub id: String,
    pub graph_signature: String,
    pub state_artifact_id: Option<String>,
}

/// The result of [`WorkflowStore::resume`]: the run's snapshot, the first
/// incomplete node to continue from, and the latest checkpoint if any.
#[derive(Debug, Clone, PartialEq)]
pub struct ResumePlan {
    pub snapshot: WorkflowRunSnapshot,
    /// The first *resumable* non-terminal node in topological order — one with
    /// no `Failed`/`Skipped` ancestor — or `None` when the run has no
    /// schedulable work left. A run with `next_node: None` but a non-empty
    /// [`blocked_nodes`](Self::blocked_nodes) is finished-in-failure, not
    /// resumable: a recovery loop must not spin on it (it needs
    /// `retry_from_node` on the failed ancestor, or a terminal disposition).
    pub next_node: Option<String>,
    /// Non-terminal nodes that can never become ready under this snapshot,
    /// paired with the terminal-but-not-completed ancestor blocking each.
    pub blocked_nodes: Vec<(String, String)>,
    pub latest_checkpoint: Option<Checkpoint>,
}

/// The workflow store. Stateless; the pool is passed to each method.
#[derive(Debug, Clone, Copy, Default)]
pub struct WorkflowStore;

impl WorkflowStore {
    #[must_use]
    pub fn new() -> Self {
        Self
    }

    /// Create a durable run from a compiled workflow: the run row (state
    /// `pending`, stamped with the graph signature) plus a `pending` node row per
    /// compiled node, in one transaction. Returns the new workflow-run id.
    ///
    /// `manifest` is the workflow YAML the graph was compiled from, stored so a
    /// daemon can **recompile and resume** the run after a restart (STEP 5.2
    /// startup recovery). `None` records no manifest — the run is durable and
    /// drivable in-process, but a recovery pass that reconstructs the graph from
    /// the store cannot pick it up (it has nothing to recompile). The production
    /// `StartWorkflow` seam always supplies one; a store-mechanics test that never
    /// recovers may pass `None`.
    pub async fn create_run(
        &self,
        pool: &SqlitePool,
        compiled: &CompiledWorkflow,
        run_id: Option<&str>,
        inputs: &Value,
        manifest: Option<&str>,
    ) -> Result<String, WorkflowStoreError> {
        let id = Uuid::now_v7().to_string();
        let now = Utc::now().to_rfc3339();
        let signature = compiled.signature();
        let inputs_json = serde_json::to_string(inputs)?;

        let mut tx = pool.begin().await?;
        sqlx::query(
            "INSERT INTO workflow_runs \
             (id, workflow_id, workflow_version, graph_signature, run_id, inputs_json, state, \
              manifest_yaml, created_at, updated_at) \
             VALUES (?, ?, ?, ?, ?, ?, 'pending', ?, ?, ?)",
        )
        .bind(&id)
        .bind(&compiled.id)
        .bind(i64::from(compiled.version))
        .bind(&signature)
        .bind(run_id)
        .bind(&inputs_json)
        .bind(manifest)
        .bind(&now)
        .bind(&now)
        .execute(&mut *tx)
        .await?;

        for node in &compiled.nodes {
            sqlx::query(
                "INSERT INTO workflow_nodes \
                 (id, workflow_run_id, node_id, state, attempt, topo_order, agent_run_id, cost_json) \
                 VALUES (?, ?, ?, 'pending', 0, ?, NULL, NULL)",
            )
            .bind(Uuid::now_v7().to_string())
            .bind(&id)
            .bind(&node.id)
            .bind(node.topo_order as i64)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(id)
    }

    /// Create a durable run **idempotently**, keyed by a client `idempotency_key`
    /// (the command's key). The run id is derived deterministically from the key,
    /// so a duplicate delivery of the same `StartWorkflow` (a client retrying after
    /// a lost acknowledgement) maps to the *same* run instead of creating a second
    /// one — the durable equivalent of the command write path's idempotency.
    ///
    /// The run row is inserted `OR IGNORE`: on a duplicate the primary-key
    /// (derived id) conflict is ignored, no second run or node set is created,
    /// and — **since the bare key is not sufficient proof of "the same
    /// request"** (P5-D2) — the already-stored run's graph signature is compared
    /// against `compiled`'s. A match returns the existing id (the genuine
    /// duplicate-delivery case); a mismatch means the same key was reused for a
    /// **different** manifest and is rejected as
    /// [`IdempotencyKeyReused`](WorkflowStoreError::IdempotencyKeyReused) rather
    /// than silently resolving to the first run's id. SQLite serialises writes,
    /// so two concurrent duplicate deliveries resolve to one run.
    ///
    /// `repository` is the checkout the run's agent nodes operate on (Phase 5
    /// T5), recorded so recovery carves each node's isolated worktree from the
    /// right tree; `None` records none and the node executor falls back to the
    /// daemon's startup repository root.
    pub async fn create_run_idempotent(
        &self,
        pool: &SqlitePool,
        compiled: &CompiledWorkflow,
        idempotency_key: &str,
        inputs: &Value,
        manifest: Option<&str>,
        repository: Option<&str>,
    ) -> Result<String, WorkflowStoreError> {
        self.create_run_idempotent_inner(
            pool,
            compiled,
            idempotency_key,
            inputs,
            IdempotentRunContext {
                manifest,
                repository,
                owner_uid: None,
            },
        )
        .await
    }

    /// Create an idempotent run whose owner is committed in the same SQLite
    /// transaction as the run and its nodes. A retry is accepted only for the
    /// same owner, preventing a cross-principal idempotency collision.
    pub async fn create_run_idempotent_owned(
        &self,
        pool: &SqlitePool,
        compiled: &CompiledWorkflow,
        idempotency_key: &str,
        inputs: &Value,
        attribution: WorkflowRunAttribution<'_>,
    ) -> Result<String, WorkflowStoreError> {
        self.create_run_idempotent_inner(
            pool,
            compiled,
            idempotency_key,
            inputs,
            IdempotentRunContext {
                manifest: attribution.manifest,
                repository: attribution.repository,
                owner_uid: Some(attribution.owner_uid),
            },
        )
        .await
    }

    /// Look up a principal-bound accepted request before consulting mutable source files.
    pub async fn accepted_request_owned(
        &self,
        pool: &SqlitePool,
        idempotency_key: &str,
        owner_uid: u32,
    ) -> Result<Option<AcceptedWorkflowRequest>, WorkflowStoreError> {
        let id = deterministic_run_id(&format!("owner:{owner_uid}:{idempotency_key}"));
        let row = sqlx::query(
            "SELECT workflow_id, inputs_json, repository, manifest_yaml, owner_uid FROM workflow_runs WHERE id = ?",
        ).bind(&id).fetch_optional(pool).await?;
        let Some(row) = row else { return Ok(None) };
        if row.get::<Option<i64>, _>("owner_uid") != Some(i64::from(owner_uid)) {
            return Err(WorkflowStoreError::IdempotencyOwnerMismatch {
                key: idempotency_key.to_owned(),
            });
        }
        Ok(Some(AcceptedWorkflowRequest {
            id,
            workflow_id: row.get("workflow_id"),
            inputs: serde_json::from_str(&row.get::<String, _>("inputs_json"))?,
            repository: row.get("repository"),
            manifest: row.get("manifest_yaml"),
        }))
    }

    async fn create_run_idempotent_inner(
        &self,
        pool: &SqlitePool,
        compiled: &CompiledWorkflow,
        idempotency_key: &str,
        inputs: &Value,
        context: IdempotentRunContext<'_>,
    ) -> Result<String, WorkflowStoreError> {
        let IdempotentRunContext {
            manifest,
            repository,
            owner_uid,
        } = context;
        // Principal-bound keys deduplicate independently: two authenticated
        // users may legitimately generate the same client-local key without
        // either blocking or adopting the other's run.
        let id = owner_uid.map_or_else(
            || deterministic_run_id(idempotency_key),
            |owner_uid| deterministic_run_id(&format!("owner:{owner_uid}:{idempotency_key}")),
        );
        let now = Utc::now().to_rfc3339();
        let signature = compiled.signature();
        let inputs_json = serde_json::to_string(inputs)?;
        let definition_digest = workflow_manifest_identity(manifest, &signature)?;
        let incoming_request_signature = workflow_request_signature(
            &signature,
            &inputs_json,
            repository,
            definition_digest.as_deref(),
        );

        let mut tx = pool.begin().await?;
        let inserted = sqlx::query(
            "INSERT OR IGNORE INTO workflow_runs \
             (id, workflow_id, workflow_version, graph_signature, run_id, inputs_json, state, \
              manifest_yaml, repository, owner_uid, created_at, updated_at) \
             VALUES (?, ?, ?, ?, NULL, ?, 'pending', ?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(&compiled.id)
        .bind(i64::from(compiled.version))
        .bind(&signature)
        .bind(&inputs_json)
        .bind(manifest)
        .bind(repository)
        .bind(owner_uid.map(i64::from))
        .bind(&now)
        .bind(&now)
        .execute(&mut *tx)
        .await?
        .rows_affected();

        // A duplicate delivery: the run (and its nodes) already exist from the
        // first application. Compare its stored signature against the incoming
        // compiled workflow's before treating this as a success (P5-D2).
        if inserted == 0 {
            let (existing_signature, existing_inputs, existing_owner, existing_repository, existing_manifest): (
                String,
                String,
                Option<i64>,
                Option<String>,
                Option<String>,
            ) = sqlx::query_as(
                "SELECT graph_signature, inputs_json, owner_uid, repository, manifest_yaml FROM workflow_runs WHERE id = ?",
            )
            .bind(&id)
            .fetch_one(&mut *tx)
            .await?;
            if let Some(owner_uid) = owner_uid {
                if existing_owner != Some(i64::from(owner_uid)) {
                    tx.commit().await?;
                    return Err(WorkflowStoreError::IdempotencyOwnerMismatch {
                        key: idempotency_key.to_owned(),
                    });
                }
            }
            // Compare the full request while SQLite still serializes the write.
            // The assembly's accepted-request lookup is only a fast path: two
            // concurrent starts can both pass it before either inserts a row.
            let existing_definition_digest =
                workflow_manifest_identity(existing_manifest.as_deref(), &existing_signature)?;
            let existing_request_signature = workflow_request_signature(
                &existing_signature,
                &existing_inputs,
                existing_repository.as_deref(),
                existing_definition_digest.as_deref(),
            );
            if existing_request_signature != incoming_request_signature {
                tx.commit().await?;
                return Err(WorkflowStoreError::IdempotencyKeyReused {
                    key: idempotency_key.to_owned(),
                    expected: existing_request_signature,
                    found: incoming_request_signature,
                });
            }
            tx.commit().await?;
            return Ok(id);
        }

        for node in &compiled.nodes {
            sqlx::query(
                "INSERT INTO workflow_nodes \
                 (id, workflow_run_id, node_id, state, attempt, topo_order, agent_run_id, cost_json) \
                 VALUES (?, ?, ?, 'pending', 0, ?, NULL, NULL)",
            )
            .bind(Uuid::now_v7().to_string())
            .bind(&id)
            .bind(&node.id)
            .bind(node.topo_order as i64)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(id)
    }

    /// Set a run's lifecycle state.
    pub async fn set_run_state(
        &self,
        pool: &SqlitePool,
        workflow_run_id: &str,
        state: WorkflowRunState,
    ) -> Result<(), WorkflowStoreError> {
        let affected =
            sqlx::query("UPDATE workflow_runs SET state = ?, updated_at = ? WHERE id = ?")
                .bind(state.as_str())
                .bind(Utc::now().to_rfc3339())
                .bind(workflow_run_id)
                .execute(pool)
                .await?
                .rows_affected();
        if affected == 0 {
            return Err(WorkflowStoreError::NotFound(workflow_run_id.to_owned()));
        }
        Ok(())
    }

    /// Transition a run to `state` **only if** its CURRENT state is one of
    /// `legal_from` — a single atomic conditional `UPDATE`, never a separate
    /// read-then-write. Mirrors the daemon's `projections::set_run_state_if_legal`
    /// (FP-3) at this crate's layer: a caller whose legality check happened
    /// against an earlier read — or, here, whose write simply races an
    /// independent writer that does not take the per-run drive lock
    /// (`PauseWorkflow`, by design — P5-D3) — cannot silently clobber a state
    /// that has since moved (the P5-D5 follow-up: the driver's own first
    /// transition into `Running` used to be an unconditional write here).
    ///
    /// Returns the number of rows affected: `1` if the transition applied,
    /// `0` if the run does not exist or its current state was not in
    /// `legal_from`.
    pub async fn set_run_state_if_legal(
        &self,
        pool: &SqlitePool,
        workflow_run_id: &str,
        legal_from: &[WorkflowRunState],
        state: WorkflowRunState,
    ) -> Result<u64, WorkflowStoreError> {
        if legal_from.is_empty() {
            // No prior state makes this transition legal — nothing can
            // match, so skip the round-trip.
            return Ok(0);
        }
        let placeholders = legal_from
            .iter()
            .map(|_| "?")
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "UPDATE workflow_runs SET state = ?, updated_at = ? \
             WHERE id = ? AND state IN ({placeholders})"
        );
        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(state.as_str())
            .bind(Utc::now().to_rfc3339())
            .bind(workflow_run_id);
        for from in legal_from {
            query = query.bind(from.as_str());
        }
        Ok(query.execute(pool).await?.rows_affected())
    }

    /// Transition a node to `state` with the given `attempt`, stamping
    /// `started_at` the first time it runs and setting `ended_at` to the terminal
    /// time — or **clearing it** when the node is not terminal, so a node retried
    /// back to `Running` never carries a stale end timestamp. `agent_run_id` and
    /// `cost` are recorded when provided (and otherwise left as they were). Leaves
    /// the durable failure reason untouched (a successful transition clears it —
    /// see [`transition_node_with_error`](Self::transition_node_with_error)).
    #[allow(clippy::too_many_arguments)]
    pub async fn transition_node(
        &self,
        pool: &SqlitePool,
        workflow_run_id: &str,
        node_id: &str,
        state: NodeState,
        attempt: u32,
        agent_run_id: Option<&str>,
        cost: Option<&Value>,
    ) -> Result<(), WorkflowStoreError> {
        self.transition_node_with_error(
            pool,
            workflow_run_id,
            node_id,
            state,
            attempt,
            agent_run_id,
            cost,
            None,
        )
        .await
    }

    /// Like [`transition_node`](Self::transition_node), but also records the
    /// node's durable failure/block reason (P5-D4, migration 0013). The reason
    /// column follows "latest reason wins": a transition to `Completed` (a
    /// success) **clears** it, so a node that failed, retried, and then completed
    /// carries no stale reason; any other transition sets `error` when a reason is
    /// supplied and otherwise preserves whatever reason was there (so a park
    /// round-trip through `WaitingApproval`/`Running` does not wipe a pending
    /// reason). A `Failed` or `Blocked` transition supplies the reason; the
    /// per-attempt history of an intermediate retry failure is the observer's,
    /// not this column's.
    #[allow(clippy::too_many_arguments)]
    pub async fn transition_node_with_error(
        &self,
        pool: &SqlitePool,
        workflow_run_id: &str,
        node_id: &str,
        state: NodeState,
        attempt: u32,
        agent_run_id: Option<&str>,
        cost: Option<&Value>,
        error: Option<&str>,
    ) -> Result<(), WorkflowStoreError> {
        let now = Utc::now().to_rfc3339();
        let cost_json = match cost {
            Some(value) => Some(serde_json::to_string(value)?),
            None => None,
        };
        let started = (state == NodeState::Running).then(|| now.clone());
        let ended = state.is_terminal().then(|| now.clone());
        // A completed node has, by definition, no failure reason — clear it. Every
        // other state sets the supplied reason or preserves the existing one.
        let clears_error = state == NodeState::Completed;

        let affected = sqlx::query(
            "UPDATE workflow_nodes SET state = ?, attempt = ?, \
             agent_run_id = COALESCE(?, agent_run_id), \
             cost_json = COALESCE(?, cost_json), \
             error = CASE WHEN ? THEN NULL ELSE COALESCE(?, error) END, \
             started_at = COALESCE(started_at, ?), \
             ended_at = ? \
             WHERE workflow_run_id = ? AND node_id = ?",
        )
        .bind(state.as_str())
        .bind(i64::from(attempt))
        .bind(agent_run_id)
        .bind(cost_json)
        .bind(clears_error)
        .bind(error)
        .bind(started)
        .bind(ended)
        .bind(workflow_run_id)
        .bind(node_id)
        .execute(pool)
        .await?
        .rows_affected();
        if affected == 0 {
            return Err(WorkflowStoreError::NotFound(format!(
                "{workflow_run_id}/{node_id}"
            )));
        }
        sqlx::query("UPDATE workflow_runs SET updated_at = ? WHERE id = ?")
            .bind(now)
            .bind(workflow_run_id)
            .execute(pool)
            .await?;
        Ok(())
    }

    /// Record a checkpoint (its state artifact is referenced by id). Returns the
    /// new checkpoint id.
    pub async fn record_checkpoint(
        &self,
        pool: &SqlitePool,
        workflow_run_id: &str,
        graph_signature: &str,
        state_artifact_id: Option<&str>,
    ) -> Result<String, WorkflowStoreError> {
        let id = Uuid::now_v7().to_string();
        sqlx::query(
            "INSERT INTO workflow_checkpoints \
             (id, workflow_run_id, graph_signature, state_artifact_id, created_at) \
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(workflow_run_id)
        .bind(graph_signature)
        .bind(state_artifact_id)
        .bind(Utc::now().to_rfc3339())
        .execute(pool)
        .await?;
        Ok(id)
    }

    /// The repository root a run's agent nodes operate on (Phase 5 T5), if one
    /// was recorded. `Ok(None)` means either the run does not exist or it was
    /// created without a repository (a store-mechanics test, a run from before
    /// the column existed, or an older client that sent none) — the node
    /// executor then falls back to the daemon's startup repository root rather
    /// than deriving it from a wandering `current_dir()`. Recorded once at
    /// creation, exactly like [`manifest`](Self::manifest), so recovery carves a
    /// node's isolated worktree from the same checkout the run started against.
    pub async fn repository(
        &self,
        pool: &SqlitePool,
        workflow_run_id: &str,
    ) -> Result<Option<String>, WorkflowStoreError> {
        let row = sqlx::query("SELECT repository FROM workflow_runs WHERE id = ?")
            .bind(workflow_run_id)
            .fetch_optional(pool)
            .await?;
        Ok(row.and_then(|row| row.get::<Option<String>, _>("repository")))
    }

    /// The most recent checkpoint for a run, if any.
    pub async fn latest_checkpoint(
        &self,
        pool: &SqlitePool,
        workflow_run_id: &str,
    ) -> Result<Option<Checkpoint>, WorkflowStoreError> {
        let row = sqlx::query(
            "SELECT id, graph_signature, state_artifact_id FROM workflow_checkpoints \
             WHERE workflow_run_id = ? ORDER BY created_at DESC, id DESC LIMIT 1",
        )
        .bind(workflow_run_id)
        .fetch_optional(pool)
        .await?;
        Ok(row.map(|r| Checkpoint {
            id: r.get("id"),
            graph_signature: r.get("graph_signature"),
            state_artifact_id: r.get("state_artifact_id"),
        }))
    }

    /// Every run **not** in a terminal state — `pending`, `running`, or `paused` —
    /// oldest first. These are the runs a daemon must reconcile on startup after a
    /// crash: for each, recompile its workflow and [`resume`](WorkflowStore::resume)
    /// from the first incomplete node (the signature guard refuses one whose graph
    /// changed). Node records are not loaded here — call
    /// [`snapshot`](WorkflowStore::snapshot) or [`resume`](WorkflowStore::resume)
    /// per run when reconciling.
    pub async fn list_incomplete_runs(
        &self,
        pool: &SqlitePool,
    ) -> Result<Vec<WorkflowRunRecord>, WorkflowStoreError> {
        let rows = sqlx::query(
            "SELECT id, workflow_id, workflow_version, graph_signature, run_id, inputs_json, state \
             FROM workflow_runs WHERE state IN ('pending', 'running', 'paused') \
             ORDER BY created_at ASC, id ASC",
        )
        .fetch_all(pool)
        .await?;
        rows.into_iter()
            .map(|row| {
                Ok(WorkflowRunRecord {
                    id: row.get("id"),
                    workflow_id: row.get("workflow_id"),
                    workflow_version: row.get::<i64, _>("workflow_version") as u32,
                    graph_signature: row.get("graph_signature"),
                    run_id: row.get("run_id"),
                    inputs: serde_json::from_str(&row.get::<String, _>("inputs_json"))?,
                    state: WorkflowRunState::parse(&row.get::<String, _>("state"))?,
                })
            })
            .collect()
    }

    /// The workflow manifest YAML a run was created from, if one was recorded
    /// (STEP 5.2 startup recovery). `Ok(None)` means either the run does not exist
    /// or it was created without a manifest (a store-mechanics test, or a run from
    /// before the column existed) — a recovery pass skips such a run because there
    /// is nothing to recompile. The daemon recompiles this YAML into the graph it
    /// resume-drives.
    pub async fn manifest(
        &self,
        pool: &SqlitePool,
        workflow_run_id: &str,
    ) -> Result<Option<String>, WorkflowStoreError> {
        let row = sqlx::query("SELECT manifest_yaml FROM workflow_runs WHERE id = ?")
            .bind(workflow_run_id)
            .fetch_optional(pool)
            .await?;
        Ok(row.and_then(|row| row.get::<Option<String>, _>("manifest_yaml")))
    }

    /// The full run + node snapshot, or `None` if the run does not exist.
    pub async fn snapshot(
        &self,
        pool: &SqlitePool,
        workflow_run_id: &str,
    ) -> Result<Option<WorkflowRunSnapshot>, WorkflowStoreError> {
        let Some(run_row) = sqlx::query(
            "SELECT workflow_id, workflow_version, graph_signature, run_id, inputs_json, state \
             FROM workflow_runs WHERE id = ?",
        )
        .bind(workflow_run_id)
        .fetch_optional(pool)
        .await?
        else {
            return Ok(None);
        };

        let run = WorkflowRunRecord {
            id: workflow_run_id.to_owned(),
            workflow_id: run_row.get("workflow_id"),
            workflow_version: run_row.get::<i64, _>("workflow_version") as u32,
            graph_signature: run_row.get("graph_signature"),
            run_id: run_row.get("run_id"),
            inputs: serde_json::from_str(&run_row.get::<String, _>("inputs_json"))?,
            state: WorkflowRunState::parse(&run_row.get::<String, _>("state"))?,
        };

        let node_rows = sqlx::query(
            "SELECT node_id, state, agent_run_id, attempt, topo_order, cost_json, error \
             FROM workflow_nodes WHERE workflow_run_id = ? ORDER BY topo_order ASC, node_id ASC",
        )
        .bind(workflow_run_id)
        .fetch_all(pool)
        .await?;
        let mut nodes = Vec::with_capacity(node_rows.len());
        for row in node_rows {
            nodes.push(WorkflowNodeRecord {
                node_id: row.get("node_id"),
                state: NodeState::parse(&row.get::<String, _>("state"))?,
                agent_run_id: row.get("agent_run_id"),
                attempt: row.get::<i64, _>("attempt") as u32,
                topo_order: row.get::<i64, _>("topo_order") as usize,
                cost: match row.get::<Option<String>, _>("cost_json") {
                    Some(json) => Some(serde_json::from_str(&json)?),
                    None => None,
                },
                error: row.get("error"),
            });
        }
        Ok(Some(WorkflowRunSnapshot { run, nodes }))
    }

    /// The set of nodes ready to run **now**: every `Pending` node all of whose
    /// dependencies are `Completed`, in topological order (STEP 5.2). Unlike
    /// [`resume`](WorkflowStore::resume)'s single first-incomplete node, this is the
    /// parallel scheduler's *frontier* — the full set an executor may launch
    /// concurrently (into isolated worktrees, Phase 5's parallel-worktrees exit
    /// criterion). **Refuses a changed graph signature.** A node with a failed,
    /// skipped, or still-running dependency is not ready; it stays blocked until its
    /// inputs complete.
    pub async fn ready_nodes(
        &self,
        pool: &SqlitePool,
        workflow_run_id: &str,
        compiled: &CompiledWorkflow,
    ) -> Result<Vec<String>, WorkflowStoreError> {
        let snapshot = self
            .snapshot(pool, workflow_run_id)
            .await?
            .ok_or_else(|| WorkflowStoreError::NotFound(workflow_run_id.to_owned()))?;
        let current = compiled.signature();
        if snapshot.run.graph_signature != current {
            return Err(WorkflowStoreError::GraphSignatureChanged {
                expected: snapshot.run.graph_signature.clone(),
                found: current,
            });
        }
        Ok(ready_node_ids(compiled, &snapshot))
    }

    /// Prepare to resume a run against a freshly compiled workflow. **Refuses a
    /// changed graph signature** (STEP 5.2); otherwise returns the snapshot, the
    /// first *resumable* incomplete node to continue from (never one stranded
    /// behind a `Failed`/`Skipped` ancestor — see [`ResumePlan::next_node`]),
    /// the permanently blocked set, and the latest checkpoint.
    pub async fn resume(
        &self,
        pool: &SqlitePool,
        workflow_run_id: &str,
        compiled: &CompiledWorkflow,
    ) -> Result<ResumePlan, WorkflowStoreError> {
        let snapshot = self
            .snapshot(pool, workflow_run_id)
            .await?
            .ok_or_else(|| WorkflowStoreError::NotFound(workflow_run_id.to_owned()))?;
        let current = compiled.signature();
        if snapshot.run.graph_signature != current {
            return Err(WorkflowStoreError::GraphSignatureChanged {
                expected: snapshot.run.graph_signature.clone(),
                found: current,
            });
        }
        let blocked_nodes = blocked_node_ids(compiled, &snapshot);
        let blocked: HashSet<&str> = blocked_nodes.iter().map(|(id, _)| id.as_str()).collect();
        let next_node = snapshot
            .nodes
            .iter()
            .find(|node| !node.state.is_terminal() && !blocked.contains(node.node_id.as_str()))
            .map(|node| node.node_id.clone());
        let latest_checkpoint = self.latest_checkpoint(pool, workflow_run_id).await?;
        Ok(ResumePlan {
            snapshot,
            next_node,
            blocked_nodes,
            latest_checkpoint,
        })
    }

    /// Re-drive a run from `node_id`: reset that node and **every node transitively
    /// downstream of it** to a fresh `Pending` state, and set the run `Running`
    /// (STEP 5.2 retry-from-node). The downstream nodes are reset too because their
    /// inputs came from the node being retried — leaving them `Completed` would
    /// resume past stale work. Each reset clears the node's attempt, timings, cost,
    /// and agent-run id so the next execution starts it clean; the returned ids are
    /// the reset set, sorted.
    ///
    /// **Refuses a changed graph signature** (like [`resume`](WorkflowStore::resume)):
    /// retrying a node only makes sense against the graph the run started on. A
    /// `node_id` absent from that graph is [`WorkflowStoreError::NotFound`]. This
    /// composes with [`resume`](WorkflowStore::resume) — after a retry-from-node the
    /// first incomplete node is the one retried.
    pub async fn retry_from_node(
        &self,
        pool: &SqlitePool,
        workflow_run_id: &str,
        node_id: &str,
        compiled: &CompiledWorkflow,
    ) -> Result<Vec<String>, WorkflowStoreError> {
        let snapshot = self
            .snapshot(pool, workflow_run_id)
            .await?
            .ok_or_else(|| WorkflowStoreError::NotFound(workflow_run_id.to_owned()))?;
        let current = compiled.signature();
        if snapshot.run.graph_signature != current {
            return Err(WorkflowStoreError::GraphSignatureChanged {
                expected: snapshot.run.graph_signature.clone(),
                found: current,
            });
        }
        if compiled.node(node_id).is_none() {
            return Err(WorkflowStoreError::NotFound(format!(
                "{workflow_run_id}/{node_id}"
            )));
        }

        // The node plus its transitive dependents, walked over the compiled graph's
        // dependent edges. A `BTreeSet` dedups (so the DAG walk terminates) and
        // sorts the result for a stable return.
        let mut to_reset: BTreeSet<String> = BTreeSet::new();
        let mut queue: VecDeque<String> = VecDeque::new();
        queue.push_back(node_id.to_owned());
        while let Some(current) = queue.pop_front() {
            if !to_reset.insert(current.clone()) {
                continue;
            }
            if let Some(node) = compiled.node(&current) {
                for dependent in &node.dependents {
                    if !to_reset.contains(dependent) {
                        queue.push_back(dependent.clone());
                    }
                }
            }
        }

        let now = Utc::now().to_rfc3339();
        let mut tx = pool.begin().await?;
        for id in &to_reset {
            sqlx::query(
                "UPDATE workflow_nodes SET state = 'pending', attempt = 0, agent_run_id = NULL, \
                 cost_json = NULL, started_at = NULL, ended_at = NULL \
                 WHERE workflow_run_id = ? AND node_id = ?",
            )
            .bind(workflow_run_id)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query("UPDATE workflow_runs SET state = 'running', updated_at = ? WHERE id = ?")
            .bind(&now)
            .bind(workflow_run_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;

        Ok(to_reset.into_iter().collect())
    }

    /// Reset a node left `Blocked` by a budget exhaustion back to `Pending` so it
    /// re-enters the ready frontier on a resume drive (the scheduler surfaces only
    /// `Pending` nodes), **preserving** its measured `cost`, block `error`,
    /// `attempt`, and `agent_run_id` — the exact opposite of
    /// [`reset_interrupted_node`](Self::reset_interrupted_node)'s clear.
    ///
    /// The preserved cost is what lets the executor's budget pre-gate re-block the
    /// node against the same durable workflow consumption WITHOUT re-running its
    /// work (so a resume that did not raise the budget re-blocks and re-pauses,
    /// never re-spending or double-counting). Only `ended_at` is cleared (the node
    /// is live again). A no-op for a node that is not `blocked`.
    pub async fn reset_blocked_node(
        &self,
        pool: &SqlitePool,
        workflow_run_id: &str,
        node_id: &str,
    ) -> Result<(), WorkflowStoreError> {
        let affected = sqlx::query(
            "UPDATE workflow_nodes SET state = 'pending', ended_at = NULL \
             WHERE workflow_run_id = ? AND node_id = ? AND state = 'blocked'",
        )
        .bind(workflow_run_id)
        .bind(node_id)
        .execute(pool)
        .await?
        .rows_affected();
        if affected == 0 {
            return Err(WorkflowStoreError::NotFound(format!(
                "{workflow_run_id}/{node_id}"
            )));
        }
        sqlx::query("UPDATE workflow_runs SET updated_at = ? WHERE id = ?")
            .bind(Utc::now().to_rfc3339())
            .bind(workflow_run_id)
            .execute(pool)
            .await?;
        Ok(())
    }

    /// Reset a node interrupted mid-execution by an earlier, crashed drive back
    /// to `Pending`, preserving its `attempt` (so a resumed retry-policy loop
    /// does not restart the count — see [`WorkflowDriver`](crate::drive::WorkflowDriver)'s
    /// resume contract) but **explicitly clearing** `agent_run_id`/`cost`/
    /// `ended_at` rather than [`transition_node`](Self::transition_node)'s
    /// COALESCE-preserve semantics (P5-D6b).
    ///
    /// `transition_node` deliberately *preserves* fields not supplied on an
    /// in-place transition (e.g. a `Running` attempt does not know its final
    /// cost yet) — that is the right contract for the normal lifecycle, but
    /// wrong for THIS reset: a node whose in-flight attempt is being thrown
    /// away must never carry forward a value tied to that abandoned attempt.
    /// A node that never re-reaches a real completion after this reset must
    /// not keep pointing at whatever agent run its previous attempt happened
    /// to record.
    pub async fn reset_interrupted_node(
        &self,
        pool: &SqlitePool,
        workflow_run_id: &str,
        node_id: &str,
        attempt: u32,
    ) -> Result<(), WorkflowStoreError> {
        let affected = sqlx::query(
            "UPDATE workflow_nodes SET state = 'pending', attempt = ?, agent_run_id = NULL, \
             cost_json = NULL, ended_at = NULL \
             WHERE workflow_run_id = ? AND node_id = ?",
        )
        .bind(i64::from(attempt))
        .bind(workflow_run_id)
        .bind(node_id)
        .execute(pool)
        .await?
        .rows_affected();
        if affected == 0 {
            return Err(WorkflowStoreError::NotFound(format!(
                "{workflow_run_id}/{node_id}"
            )));
        }
        sqlx::query("UPDATE workflow_runs SET updated_at = ? WHERE id = ?")
            .bind(Utc::now().to_rfc3339())
            .bind(workflow_run_id)
            .execute(pool)
            .await?;
        Ok(())
    }

    /// The most recent runs of one repository, newest first — what the agent-facing
    /// `workflow.query` tool lists when it is asked about a repository rather than a
    /// single run (rubric 5). The synthetic board run
    /// ([`ensure_board_run`](WorkflowStore::ensure_board_run)) is excluded: it is a
    /// storage device for the task board, not a workflow anyone ran.
    pub async fn list_runs_for_repository(
        &self,
        pool: &SqlitePool,
        repository: &str,
        limit: u32,
    ) -> Result<Vec<WorkflowRunRecord>, WorkflowStoreError> {
        let rows = sqlx::query(
            "SELECT id, workflow_id, workflow_version, graph_signature, run_id, inputs_json, state \
             FROM workflow_runs WHERE repository = ? AND workflow_id != 'repository-board' \
             ORDER BY created_at DESC, id DESC LIMIT ?",
        )
        .bind(repository)
        .bind(i64::from(limit))
        .fetch_all(pool)
        .await?;
        rows.into_iter()
            .map(|row| {
                Ok(WorkflowRunRecord {
                    id: row.get("id"),
                    workflow_id: row.get("workflow_id"),
                    workflow_version: row.get::<i64, _>("workflow_version") as u32,
                    graph_signature: row.get("graph_signature"),
                    run_id: row.get("run_id"),
                    inputs: serde_json::from_str(&row.get::<String, _>("inputs_json"))?,
                    state: WorkflowRunState::parse(&row.get::<String, _>("state"))?,
                })
            })
            .collect()
    }

    /// Ensure the **synthetic board run** backing a repository task board exists
    /// (kanban, migration 0019). `board_id` is the stable
    /// `codypendent_protocol::board_scope_id` string (`board:<canonical repo>`)
    /// that doubles as the blackboard hub key; `repository` is recorded in the
    /// run's `inputs_json` and `repository` column for attribution. Inserted
    /// `OR IGNORE` in the terminal state `completed`, so startup recovery,
    /// `list_incomplete_runs`, and every drive path ignore it — it exists only
    /// to satisfy `blackboard_items.workflow_run_id`'s FK and to key the board's
    /// reads/subscriptions. Idempotent: a second call is a no-op.
    pub async fn ensure_board_run(
        &self,
        pool: &SqlitePool,
        board_id: &str,
        repository: &str,
    ) -> Result<(), WorkflowStoreError> {
        let now = Utc::now().to_rfc3339();
        let inputs = serde_json::to_string(&serde_json::json!({ "repository": repository }))?;
        sqlx::query(
            "INSERT OR IGNORE INTO workflow_runs \
             (id, workflow_id, workflow_version, graph_signature, run_id, inputs_json, state, \
              manifest_yaml, repository, created_at, updated_at) \
             VALUES (?, 'repository-board', 1, 'board', NULL, ?, 'completed', NULL, ?, ?, ?)",
        )
        .bind(board_id)
        .bind(&inputs)
        .bind(repository)
        .bind(&now)
        .bind(&now)
        .execute(pool)
        .await?;
        Ok(())
    }

    /// Mark every still-`Pending` node of a run `Skipped` — the cancel drain (T9):
    /// a cancelled run's un-started nodes will never run, so they land in the one
    /// no-producer terminal node state a `CancelWorkflow` newly produces (alongside
    /// a `Cancelled` run). Stamps `ended_at`. Nodes that are `Running` (an in-flight
    /// attempt) are left untouched — those are interrupted through the agent-run
    /// cancellation machinery and drain via the driver, not skipped here — as are
    /// already-terminal nodes. Returns how many nodes were skipped, in caller order
    /// so the daemon can publish a `Skipped` transition for each newly-skipped node.
    pub async fn skip_pending_nodes(
        &self,
        pool: &SqlitePool,
        workflow_run_id: &str,
    ) -> Result<Vec<String>, WorkflowStoreError> {
        // The ids about to be skipped, read before the update so the caller learns
        // exactly which nodes newly transitioned (a re-run cancel finds none).
        let skipped: Vec<String> =
            sqlx::query_scalar("SELECT node_id FROM workflow_nodes WHERE workflow_run_id = ? AND state = 'pending' ORDER BY topo_order")
                .bind(workflow_run_id)
                .fetch_all(pool)
                .await?;
        if skipped.is_empty() {
            return Ok(skipped);
        }
        sqlx::query(
            "UPDATE workflow_nodes SET state = 'skipped', ended_at = ? \
             WHERE workflow_run_id = ? AND state = 'pending'",
        )
        .bind(Utc::now().to_rfc3339())
        .bind(workflow_run_id)
        .execute(pool)
        .await?;
        sqlx::query("UPDATE workflow_runs SET updated_at = ? WHERE id = ?")
            .bind(Utc::now().to_rfc3339())
            .bind(workflow_run_id)
            .execute(pool)
            .await?;
        Ok(skipped)
    }
}

/// A deterministic workflow-run id derived from a command's idempotency key, so a
/// duplicate `StartWorkflow` delivery resolves to the same run (the anchor
/// [`WorkflowStore::create_run_idempotent`] inserts on). A `wfrun-` prefix keeps
/// it distinguishable from a random `create_run` id at a glance; the 128-bit SHA-256
/// prefix is collision-resistant for distinct keys.
fn deterministic_run_id(idempotency_key: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(b"workflow-run\x00");
    hasher.update(idempotency_key.as_bytes());
    format!("wfrun-{}", hex::encode(&hasher.finalize()[..16]))
}

/// A provided manifest is execution provenance, never an opaque fallback string.
/// `None` remains the legacy store-mechanics path without restart provenance.
fn workflow_manifest_identity(
    manifest: Option<&str>,
    graph_signature: &str,
) -> Result<Option<String>, WorkflowStoreError> {
    let Some(manifest) = manifest else {
        return Ok(None);
    };
    let definition = crate::parse_definition(manifest).map_err(|_| {
        WorkflowStoreError::Corrupt("workflow request manifest cannot be parsed".to_owned())
    })?;
    let compiled = crate::compile::compile(&definition).map_err(|_| {
        WorkflowStoreError::Corrupt("workflow request manifest cannot be compiled".to_owned())
    })?;
    if compiled.signature() != graph_signature {
        return Err(WorkflowStoreError::Corrupt(
            "workflow request manifest does not match its compiled graph".to_owned(),
        ));
    }
    Ok(Some(crate::workflow_definition_digest(&definition)?))
}

fn workflow_request_signature(
    graph_signature: &str,
    inputs_json: &str,
    repository: Option<&str>,
    definition_digest: Option<&str>,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(graph_signature.as_bytes());
    hasher.update([0]);
    hasher.update(inputs_json.as_bytes());
    // Frame optional identities explicitly: None and an empty value must never
    // collide, nor may a repository suffix become a definition prefix.
    for value in [repository, definition_digest] {
        match value {
            Some(value) => {
                hasher.update([1]);
                hasher.update((value.len() as u64).to_le_bytes());
                hasher.update(value.as_bytes());
            }
            None => hasher.update([0]),
        }
    }
    hex::encode(hasher.finalize())
}

/// The pure scheduling core of [`WorkflowStore::ready_nodes`]: the ids of the
/// nodes ready to run in `snapshot`, in the compiled graph's topological order. A
/// node is ready when its own state is `Pending` and every dependency is
/// `Completed`. Kept a free function (no pool) so the frontier logic is testable
/// on its own and reusable by an in-memory executor.
#[must_use]
pub fn ready_node_ids(compiled: &CompiledWorkflow, snapshot: &WorkflowRunSnapshot) -> Vec<String> {
    use std::collections::HashMap;
    let states: HashMap<&str, NodeState> = snapshot
        .nodes
        .iter()
        .map(|node| (node.node_id.as_str(), node.state))
        .collect();
    // `compiled.nodes` are already topologically ordered, so filtering in place
    // yields a topologically ordered frontier.
    compiled
        .nodes
        .iter()
        .filter(|node| states.get(node.id.as_str()) == Some(&NodeState::Pending))
        .filter(|node| {
            node.depends_on
                .iter()
                .all(|dep| states.get(dep.as_str()) == Some(&NodeState::Completed))
        })
        .map(|node| node.id.clone())
        .collect()
}

/// The non-terminal nodes that can never become ready under `snapshot`: a
/// dependency — direct or transitive — ended `Failed` or `Skipped` (terminal
/// but not `Completed`), so [`ready_node_ids`] will never surface them. Each is
/// paired with its blocking ancestor. Pure, like [`ready_node_ids`], and the
/// half [`WorkflowStore::resume`] uses to keep `next_node` honest: without it,
/// a recovery loop composing `list_incomplete_runs` + `resume` livelocked on a
/// run whose first incomplete node was stranded behind a failure.
#[must_use]
pub fn blocked_node_ids(
    compiled: &CompiledWorkflow,
    snapshot: &WorkflowRunSnapshot,
) -> Vec<(String, String)> {
    use std::collections::HashMap;
    let states: HashMap<&str, NodeState> = snapshot
        .nodes
        .iter()
        .map(|node| (node.node_id.as_str(), node.state))
        .collect();
    // Propagate blockers in topological order: a node is blocked by a
    // dependency that itself ended Failed/Skipped, or by whatever blocks a
    // dependency. `compiled.nodes` are topologically ordered, so each
    // dependency's entry is settled before its dependents are visited.
    let mut blocker_of: HashMap<&str, &str> = HashMap::new();
    let mut blocked = Vec::new();
    for node in &compiled.nodes {
        let mut blocker: Option<&str> = None;
        for dep in &node.depends_on {
            match states.get(dep.as_str()) {
                Some(NodeState::Failed) | Some(NodeState::Skipped) => {
                    blocker = Some(dep.as_str());
                    break;
                }
                _ => {}
            }
            if let Some(upstream) = blocker_of.get(dep.as_str()) {
                blocker = Some(upstream);
                break;
            }
        }
        if let Some(blocking) = blocker {
            blocker_of.insert(node.id.as_str(), blocking);
            let live = states
                .get(node.id.as_str())
                .map(|state| !state.is_terminal())
                .unwrap_or(false);
            if live {
                blocked.push((node.id.clone(), blocking.to_owned()));
            }
        }
    }
    blocked
}
