//! The daemon's implementation of `codypendent_runtime::agent::RoutingOutcomeSink`
//! (outcome 11): folds a finished run's result into the model's stored
//! per-task-class success table — the map `codypendent_routing`'s classifier
//! actually routes on.
//!
//! The writer (`ModelProfileStore::record_outcome`) and the reader (the router)
//! both existed; nothing called the writer, so `performance.task_class_success`
//! was permanently empty and the nine-class classifier could never change a
//! decision. This is the missing caller. It lives behind the runtime's
//! pool-erased seam because `codypendent-runtime` cannot name `SqlitePool`
//! (ADR-009), the same reason `RunJournal` and `ArtifactSink` are seams.

use async_trait::async_trait;
use codypendent_daemon::model_profiles::ModelProfileStore;
use codypendent_protocol::{ModelId, RunId};
use codypendent_routing::TaskClass;
use codypendent_runtime::agent::{
    ModelUsage, RoutingOutcome, RoutingOutcomeSink, VerificationStatus,
};
use sqlx::SqlitePool;

/// Folds terminal run outcomes into the model-profile store on the daemon's pool.
pub struct PoolRoutingOutcomes {
    pool: SqlitePool,
    requested: Option<ModelId>,
    route: String,
}

impl PoolRoutingOutcomes {
    #[must_use]
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            requested: None,
            route: "workflow".into(),
        }
    }
    pub fn for_launch(mut self, requested: Option<ModelId>, route: String) -> Self {
        self.requested = requested;
        self.route = route;
        self
    }

    async fn begin(
        &self,
        run: RunId,
        model: &ModelId,
        endpoint: Option<String>,
        class: TaskClass,
        settings_digest: Option<String>,
    ) -> anyhow::Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let now = chrono::Utc::now().to_rfc3339();
        let id = run.to_string();
        sqlx::query("INSERT INTO model_attempts(run_id,request_no,selected_model,endpoint,task_class,dispatched_at,settings_digest)
            SELECT ?,COALESCE(MAX(request_no),0)+1,?,?,?,?,? FROM model_attempts WHERE run_id=?")
            .bind(&id).bind(&model.0).bind(&endpoint).bind(class.as_str()).bind(&now).bind(&settings_digest).bind(&id)
            .execute(&mut *tx).await?;
        sqlx::query("INSERT INTO execution_observations(owner_uid,run_id,attempt,node_id,session_id,repository_id,
            model_id,endpoint,task_class,observed_at,requested_model,route,model_version)
            SELECT s.owner_uid,r.id,0,'',s.id,s.repository_id,?,?,?,?,?,?,(SELECT execution_version FROM model_profiles
            WHERE model_id=? AND endpoint=?) FROM runs r JOIN sessions s ON s.id=r.session_id
            WHERE r.id=? AND s.owner_uid IS NOT NULL
            ON CONFLICT(run_id,attempt,node_id) DO UPDATE SET
            model_id=excluded.model_id, endpoint=excluded.endpoint,task_class=excluded.task_class,
            model_version=excluded.model_version,route=excluded.route,requested_model=excluded.requested_model,
            escalation_count=COALESCE(execution_observations.escalation_count,0) + (execution_observations.model_id IS NOT excluded.model_id)")
            .bind(&model.0).bind(&endpoint).bind(class.as_str()).bind(&now).bind(self.requested.as_ref().map(|m|&m.0))
            .bind(&self.route).bind(&model.0).bind(&endpoint).bind(&id).execute(&mut *tx).await?;
        sqlx::query("UPDATE execution_observations SET settings_digest=? WHERE run_id=? AND node_id='' AND attempt=0")
            .bind(settings_digest).bind(&id).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }
}

#[async_trait]
impl RoutingOutcomeSink for PoolRoutingOutcomes {
    async fn dispatch(
        &self,
        run: RunId,
        model: &ModelId,
        endpoint: Option<String>,
        class: TaskClass,
        settings_digest: Option<String>,
    ) -> Result<(), String> {
        self.begin(run, model, endpoint, class, settings_digest)
            .await
            .map_err(|e| e.to_string())
    }
    async fn response(
        &self,
        run: RunId,
        serving: Option<&ModelId>,
        usage: Option<ModelUsage>,
        outcome: &str,
    ) -> Result<(), String> {
        let json = usage
            .map(|u| serde_json::to_string(&u))
            .transpose()
            .map_err(|e| e.to_string())?;
        sqlx::query("UPDATE model_attempts SET serving_model=?, usage_json=?, outcome=?
          WHERE run_id=? AND request_no=(SELECT MAX(request_no) FROM model_attempts WHERE run_id=?)")
          .bind(serving.map(|m|&m.0)).bind(json).bind(outcome).bind(run.to_string()).bind(run.to_string())
          .execute(&self.pool).await.map_err(|e|e.to_string())?;
        Ok(())
    }
    async fn verification(&self, run: RunId, status: VerificationStatus) -> Result<(), String> {
        let status = serde_json::to_value(status).map_err(|e| e.to_string())?;
        let status = status.as_str();
        let mut tx = self.pool.begin().await.map_err(|e| e.to_string())?;
        sqlx::query("UPDATE execution_observations SET verification=? WHERE run_id=? AND node_id='' AND attempt=0")
            .bind(status).bind(run.to_string()).execute(&mut *tx).await.map_err(|e|e.to_string())?;
        sqlx::query("UPDATE model_attempts SET verification=? WHERE run_id=? AND request_no=(SELECT MAX(request_no) FROM model_attempts WHERE run_id=?)")
            .bind(status).bind(run.to_string()).bind(run.to_string()).execute(&mut *tx).await.map_err(|e|e.to_string())?;
        tx.commit().await.map_err(|e| e.to_string())
    }
    async fn record(&self, outcome: RoutingOutcome<'_>) -> Result<(), String> {
        let learn: bool = sqlx::query_scalar(
            "SELECT s.evaluation=0 AND NOT EXISTS (SELECT 1 FROM events e
                WHERE e.session_id=s.id AND json_extract(e.body,'$.run_id')=r.id
                AND json_extract(e.body,'$.type')='SteeringApplied')
             FROM runs r JOIN sessions s ON s.id=r.session_id WHERE r.id=?",
        )
        .bind(outcome.run_id.to_string())
        .fetch_one(&self.pool)
        .await
        .map_err(|e| e.to_string())?;
        if !learn {
            return Ok(());
        }
        // `record_outcome` returns `Ok(false)` when no profile row exists for
        // (model, endpoint) — a model that was never benched. That is the
        // designed no-op, not an error: creating a row here would make a model
        // with no MEASURED capabilities routable off a bare success count,
        // which is exactly the fabricated-evidence failure the profile store
        // exists to prevent.
        ModelProfileStore::new()
            .record_outcome(
                &self.pool,
                outcome.model,
                outcome.endpoint,
                outcome.task_class,
                outcome.success,
                &outcome.run_id.to_string(),
            )
            .await
            .map(|_folded| ())
            .map_err(|error| error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codypendent_daemon::{ledger, projections};
    use codypendent_protocol::{Actor, AgentMode, EventBody, SessionId, UsageCoverage};
    #[tokio::test]
    async fn dispatch_precedes_usage_and_retains_a_changed_solver() {
        let dir = tempfile::tempdir().unwrap();
        let pool = codypendent_daemon::db::open_database(&dir.path().join("routing.db"))
            .await
            .unwrap();
        let session = SessionId::new();
        let run = RunId::new();
        ledger::create_session(&pool, session, "test")
            .await
            .unwrap();
        sqlx::query("UPDATE sessions SET owner_uid=23 WHERE id=?")
            .bind(session.to_string())
            .execute(&pool)
            .await
            .unwrap();
        projections::insert_run(&pool, run, session, "fix", AgentMode::Build, "auto", "{}")
            .await
            .unwrap();
        let sink = PoolRoutingOutcomes::new(pool.clone())
            .for_launch(Some(ModelId("auto".into())), "balanced".into());
        for model in ["a", "b"] {
            let model = ModelId(model.into());
            sink.dispatch(
                run,
                &model,
                Some("local".into()),
                TaskClass::SmallBugFix,
                Some("digest".into()),
            )
            .await
            .unwrap();
            sink.response(run, Some(&model), None, "response")
                .await
                .unwrap();
        }
        sink.verification(run, VerificationStatus::Verified)
            .await
            .unwrap();
        let now = chrono::Utc::now();
        for coverage in [
            None,
            Some(UsageCoverage {
                requests: 2,
                cost_requests: 1,
                ..Default::default()
            }),
        ] {
            ledger::append_run_usage(
                &pool,
                session,
                &Actor::System,
                &EventBody::RunUsage {
                    run_id: run,
                    prompt_tokens: Some(11),
                    completion_tokens: None,
                    cost_micros: Some(91),
                    coverage,
                },
                now,
            )
            .await
            .unwrap();
            let r:(String,String,String,String,String,Option<String>,i64,String)=
            sqlx::query_as("SELECT requested_model,model_id,task_class,verification,observed_at,usage_coverage,escalation_count,settings_digest FROM execution_observations WHERE owner_uid=23")
                .fetch_one(&pool).await.unwrap();
            assert_eq!(
                r,
                (
                    "auto".into(),
                    "b".into(),
                    TaskClass::SmallBugFix.as_str().into(),
                    "verified".into(),
                    now.to_rfc3339(),
                    coverage.map(|c| serde_json::to_string(&c).unwrap()),
                    1,
                    "digest".into()
                )
            );
        }
        let solvers: Vec<String> =
            sqlx::query_scalar("SELECT serving_model FROM model_attempts ORDER BY request_no")
                .fetch_all(&pool)
                .await
                .unwrap();
        assert_eq!(solvers, ["a", "b"]);
    }
}
