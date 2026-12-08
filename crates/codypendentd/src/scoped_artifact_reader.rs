//! Run-scoped, bounded access to stored artifacts.

use std::sync::Arc;

use codypendent_daemon::artifacts::{ArtifactStore, Provenance, ProvenanceSource};
use codypendent_daemon::projections;
use codypendent_protocol::{ArtifactRef, DataClassification, RunId, SessionId};
use codypendent_runtime::tools::{
    ArtifactReadRequest, ArtifactReader, ClosureReader, LoadedArtifact, MAX_PAGE_BYTES,
};
use sqlx::SqlitePool;
#[path = "artifact_integrity.rs"]
mod integrity;
use integrity::ArtifactIntegrity;

pub(crate) fn scoped_artifact_reader(
    pool: &SqlitePool,
    store: ArtifactStore,
    session: SessionId,
    run: RunId,
) -> Arc<dyn ArtifactReader> {
    let pool = pool.clone();
    let integrity = Arc::new(ArtifactIntegrity::default());
    Arc::new(ClosureReader(move |request| {
        let pool = pool.clone();
        let store = store.clone();
        let integrity = integrity.clone();
        async move { read_scoped(&pool, &store, &integrity, session, run, request).await }
    }))
}

type ArtifactRow = (String, String, i64, String, String);

async fn read_scoped(
    pool: &SqlitePool,
    store: &ArtifactStore,
    integrity: &ArtifactIntegrity,
    session: SessionId,
    run: RunId,
    request: ArtifactReadRequest,
) -> anyhow::Result<Option<LoadedArtifact>> {
    if request.session_id != session
        || request.run_id != run
        || projections::run_session(pool, run).await? != Some(session)
    {
        return Ok(None);
    }
    anyhow::ensure!(
        (1..=MAX_PAGE_BYTES).contains(&request.max_bytes),
        "invalid artifact byte budget"
    );
    let row: Option<ArtifactRow> = sqlx::query_as(
        "SELECT sha256, media_type, byte_length, classification, provenance_json FROM artifacts WHERE id = ?",
    ).bind(request.id.to_string()).fetch_optional(pool).await?;
    let Some((sha256, media_type, byte_length, classification, provenance_json)) = row else {
        return Ok(None);
    };
    let sensitivity = match classification.as_str() {
        "Public" => DataClassification::Public,
        "Internal" => DataClassification::Internal,
        "Confidential" => DataClassification::Confidential,
        _ => return Ok(None),
    };
    let Ok(byte_length) = u64::try_from(byte_length) else {
        return Ok(None);
    };
    let expected = ArtifactRef {
        id: request.id,
        sha256,
        media_type,
        byte_length,
        sensitivity,
    };
    if !visible_reference(pool, session, run, &expected).await?
        && !visible_run_output(pool, session, run, &provenance_json).await?
    {
        return Ok(None);
    }
    anyhow::ensure!(
        request.offset <= byte_length,
        "artifact offset exceeds stored byte length"
    );
    let mut file = store.open_regular(pool, request.id).await?;
    let (bytes, _) = integrity
        .read_page(
            &mut file,
            &expected.sha256,
            byte_length,
            request.offset,
            request.max_bytes,
        )
        .await?;
    Ok(Some(LoadedArtifact {
        media_type: expected.media_type,
        total_bytes: byte_length,
        bytes,
    }))
}

async fn visible_run_output(
    pool: &SqlitePool,
    session: SessionId,
    run: RunId,
    json: &str,
) -> anyhow::Result<bool> {
    let Ok(Provenance {
        source: ProvenanceSource::ToolOutput { run_id, .. },
        ..
    }) = serde_json::from_str::<Provenance>(json)
    else {
        return Ok(false);
    };
    if run_id == run {
        return Ok(true);
    }
    if projections::run_session(pool, run_id).await? != Some(session) {
        return Ok(false);
    }
    let (source, current): (Option<i64>, Option<i64>) = sqlx::query_as(
        "SELECT MIN(CASE WHEN json_extract(body, '$.run_id') = ? THEN sequence END),
                MIN(CASE WHEN json_extract(body, '$.run_id') = ? THEN sequence END)
         FROM events WHERE session_id = ? AND json_extract(body, '$.type') = 'RunStarted'",
    )
    .bind(run_id.to_string())
    .bind(run.to_string())
    .bind(session.to_string())
    .fetch_one(pool)
    .await?;
    Ok(source
        .zip(current)
        .is_some_and(|(source, current)| source <= current))
}

async fn visible_reference(
    pool: &SqlitePool,
    session: SessionId,
    run: RunId,
    expected: &ArtifactRef,
) -> anyhow::Result<bool> {
    let reference: Option<String> = sqlx::query_scalar(
        "SELECT CASE json_extract(body, '$.type')
           WHEN 'RunCompleted' THEN json_extract(body, '$.chronicle')
           ELSE json_extract(body, '$.artifact') END
         FROM events WHERE session_id = ?
         AND (sequence <= (SELECT MIN(sequence) FROM events WHERE session_id = ?
                           AND json_extract(body, '$.type') = 'RunStarted'
                           AND json_extract(body, '$.run_id') = ?)
              OR json_extract(body, '$.run_id') = ?)
         AND (
           (json_extract(body, '$.type') IN ('ToolCompleted', 'PatchProposed')
            AND json_extract(body, '$.artifact.id') = ?)
           OR (json_extract(body, '$.type') = 'RunCompleted'
               AND json_extract(body, '$.chronicle.id') = ?))
         ORDER BY sequence LIMIT 1",
    )
    .bind(session.to_string())
    .bind(session.to_string())
    .bind(run.to_string())
    .bind(run.to_string())
    .bind(expected.id.to_string())
    .bind(expected.id.to_string())
    .fetch_optional(pool)
    .await?;
    Ok(reference.is_some_and(|json| {
        serde_json::from_str::<ArtifactRef>(&json).is_ok_and(|reference| reference == *expected)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use codypendent_daemon::ledger;
    use codypendent_protocol::{Actor, AgentMode, ArtifactId, EventBody, ToolOutcome};
    use codypendent_runtime::tools::decode_byte_page;

    struct Fixture {
        _directory: tempfile::TempDir,
        pool: SqlitePool,
        store: ArtifactStore,
        session: SessionId,
        run: RunId,
    }

    impl Fixture {
        async fn new() -> Self {
            let directory = tempfile::tempdir().unwrap();
            let pool = codypendent_daemon::db::open_database(&directory.path().join("test.db"))
                .await
                .unwrap();
            let store = ArtifactStore::new(directory.path().join("artifacts"));
            let session = SessionId::new();
            ledger::create_session(&pool, session, "scoped artifact test")
                .await
                .unwrap();
            let run = new_run(&pool, session).await;
            Self {
                _directory: directory,
                pool,
                store,
                session,
                run,
            }
        }

        fn request(&self, id: ArtifactId) -> ArtifactReadRequest {
            ArtifactReadRequest {
                session_id: self.session,
                run_id: self.run,
                id,
                offset: 0,
                max_bytes: 512,
            }
        }

        async fn read(
            &self,
            request: ArtifactReadRequest,
        ) -> anyhow::Result<Option<LoadedArtifact>> {
            scoped_artifact_reader(&self.pool, self.store.clone(), self.session, self.run)
                .load(request)
                .await
        }
    }

    async fn new_run(pool: &SqlitePool, session: SessionId) -> RunId {
        let run = RunId::new();
        projections::insert_run(pool, run, session, "test", AgentMode::Ask, "{}", "{}")
            .await
            .unwrap();
        run
    }

    async fn cite(pool: &SqlitePool, session: SessionId, run: RunId, reference: ArtifactRef) {
        ledger::append_next_event(
            pool,
            session,
            &Actor::System,
            &EventBody::ToolCompleted {
                run_id: run,
                tool: "shell.run".into(),
                outcome: ToolOutcome::Succeeded,
                artifact: Some(reference),
            },
            Utc::now(),
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn current_run_pages_are_bounded_and_context_cannot_be_switched() {
        let fixture = Fixture::new().await;
        let bytes = [vec![b'a'; 243_000], b"MIDDLE".to_vec(), vec![b'z'; 243_000]].concat();
        let artifact = fixture
            .store
            .put(
                &fixture.pool,
                "text/plain",
                DataClassification::Internal,
                Provenance::tool_output("shell.run", fixture.run),
                &bytes,
            )
            .await
            .unwrap();
        let mut request = fixture.request(artifact.id);
        request.offset = 243_000;
        let page = fixture.read(request).await.unwrap().unwrap();
        assert_eq!(page.total_bytes, bytes.len() as u64);
        assert_eq!(page.bytes.len(), 515);
        let decoded = decode_byte_page(
            &page.bytes,
            request.offset,
            page.total_bytes,
            request.max_bytes,
        )
        .unwrap();
        assert!(decoded.content.starts_with("MIDDLE"));
        assert_eq!(decoded.next_offset, Some(243_512));
        eprintln!(
            "artifact bytes={} page_read={} page_content={}",
            bytes.len(),
            page.bytes.len(),
            decoded.content.len()
        );
        request.session_id = SessionId::new();
        assert!(fixture.read(request).await.unwrap().is_none());
        request = fixture.request(artifact.id);
        request.run_id = RunId::new();
        assert!(fixture.read(request).await.unwrap().is_none());
        request = fixture.request(artifact.id);
        request.offset = bytes.len() as u64 + 1;
        assert!(fixture.read(request).await.is_err());
        request.offset -= 1;
        assert!(fixture
            .read(request)
            .await
            .unwrap()
            .unwrap()
            .bytes
            .is_empty());
    }

    #[tokio::test]
    async fn copied_fork_refs_survive_but_parent_future_and_prose_ids_do_not_authorize() {
        let fixture = Fixture::new().await;
        let source = SessionId::new();
        ledger::create_session(&fixture.pool, source, "parent")
            .await
            .unwrap();
        let source_run = new_run(&fixture.pool, source).await;
        let artifact = fixture
            .store
            .put(
                &fixture.pool,
                "text/plain",
                DataClassification::Internal,
                Provenance::tool_output("shell.run", source_run),
                b"past result",
            )
            .await
            .unwrap();
        cite(&fixture.pool, source, source_run, artifact.clone()).await;
        assert!(fixture
            .read(fixture.request(artifact.id))
            .await
            .unwrap()
            .is_none());
        let events = ledger::load_events(&fixture.pool, source).await.unwrap();
        let copied_run = new_run(&fixture.pool, fixture.session).await;
        let mut transaction = fixture.pool.begin().await.unwrap();
        ledger::copy_events_remapped(
            &mut transaction,
            fixture.session,
            &events,
            &std::collections::HashMap::from([(source_run, copied_run)]),
        )
        .await
        .unwrap();
        transaction.commit().await.unwrap();
        ledger::append_next_event(
            &fixture.pool,
            fixture.session,
            &Actor::System,
            &EventBody::RunStarted {
                run_id: fixture.run,
                objective: "current".into(),
                mode: AgentMode::Ask,
            },
            Utc::now(),
        )
        .await
        .unwrap();
        assert_eq!(
            fixture
                .read(fixture.request(artifact.id))
                .await
                .unwrap()
                .unwrap()
                .bytes,
            b"past result"
        );
        let future = fixture
            .store
            .put(
                &fixture.pool,
                "text/plain",
                DataClassification::Internal,
                Provenance::tool_output("shell.run", source_run),
                b"future parent result",
            )
            .await
            .unwrap();
        cite(&fixture.pool, source, source_run, future.clone()).await;
        ledger::append_next_event(
            &fixture.pool,
            fixture.session,
            &Actor::System,
            &EventBody::NoteAppended {
                text: serde_json::to_string(&future).unwrap(),
                run_id: None,
            },
            Utc::now(),
        )
        .await
        .unwrap();
        assert!(fixture
            .read(fixture.request(future.id))
            .await
            .unwrap()
            .is_none());
        let mut forged = future.clone();
        forged.sha256 = artifact.sha256;
        cite(&fixture.pool, fixture.session, fixture.run, forged).await;
        assert!(fixture
            .read(fixture.request(future.id))
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn prior_stderr_is_visible_but_future_or_other_session_outputs_are_not() {
        let fixture = Fixture::new().await;
        let prior = new_run(&fixture.pool, fixture.session).await;
        for run in [prior, fixture.run] {
            ledger::append_next_event(
                &fixture.pool,
                fixture.session,
                &Actor::System,
                &EventBody::RunStarted {
                    run_id: run,
                    objective: "test".into(),
                    mode: AgentMode::Ask,
                },
                Utc::now(),
            )
            .await
            .unwrap();
        }
        let stderr = fixture
            .store
            .put(
                &fixture.pool,
                "text/plain",
                DataClassification::Internal,
                Provenance::tool_output("shell.run:stderr", prior),
                b"previous stderr",
            )
            .await
            .unwrap();
        assert_eq!(
            fixture
                .read(fixture.request(stderr.id))
                .await
                .unwrap()
                .unwrap()
                .bytes,
            b"previous stderr"
        );
        let future = new_run(&fixture.pool, fixture.session).await;
        ledger::append_next_event(
            &fixture.pool,
            fixture.session,
            &Actor::System,
            &EventBody::RunStarted {
                run_id: future,
                objective: "future".into(),
                mode: AgentMode::Ask,
            },
            Utc::now(),
        )
        .await
        .unwrap();
        let future_output = fixture
            .store
            .put(
                &fixture.pool,
                "text/plain",
                DataClassification::Internal,
                Provenance::tool_output("shell.run:stderr", future),
                b"future stderr",
            )
            .await
            .unwrap();
        cite(
            &fixture.pool,
            fixture.session,
            future,
            future_output.clone(),
        )
        .await;
        assert!(fixture
            .read(fixture.request(future_output.id))
            .await
            .unwrap()
            .is_none());
        let other = SessionId::new();
        ledger::create_session(&fixture.pool, other, "other")
            .await
            .unwrap();
        let other_run = new_run(&fixture.pool, other).await;
        let other_output = fixture
            .store
            .put(
                &fixture.pool,
                "text/plain",
                DataClassification::Internal,
                Provenance::tool_output("shell.run:stderr", other_run),
                b"other stderr",
            )
            .await
            .unwrap();
        assert!(fixture
            .read(fixture.request(other_output.id))
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn stored_classification_and_missing_or_corrupt_blobs_fail_closed() {
        let fixture = Fixture::new().await;
        for classification in [DataClassification::Secret, DataClassification::Unknown] {
            let artifact = fixture
                .store
                .put(
                    &fixture.pool,
                    "text/plain",
                    classification,
                    Provenance::tool_output("shell.run", fixture.run),
                    b"classified",
                )
                .await
                .unwrap();
            assert!(fixture
                .read(fixture.request(artifact.id))
                .await
                .unwrap()
                .is_none());
        }
        assert!(fixture
            .read(fixture.request(ArtifactId::new()))
            .await
            .unwrap()
            .is_none());
        let artifact = fixture
            .store
            .put(
                &fixture.pool,
                "text/plain",
                DataClassification::Internal,
                Provenance::tool_output("shell.run", fixture.run),
                b"valid",
            )
            .await
            .unwrap();
        sqlx::query("UPDATE artifacts SET byte_length = byte_length + 1 WHERE id = ?")
            .bind(artifact.id.to_string())
            .execute(&fixture.pool)
            .await
            .unwrap();
        assert!(fixture
            .read(fixture.request(artifact.id))
            .await
            .unwrap_err()
            .to_string()
            .contains("byte length"));
    }
}
