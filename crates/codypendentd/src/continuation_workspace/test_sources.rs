//! Recover test-file ownership from the same durable handoffs used by Build.
//! No history, an incomplete review or a broken handoff means every test
//! present at launch keeps the ordinary supplied-test protection.
use super::*;
use anyhow::ensure;
use codypendent_daemon::artifacts::ArtifactStore;
use codypendent_daemon::worktrees::{launch_checkpoint, launch_review_tree};
use codypendent_protocol::{AgentMode, ArtifactRef};
use codypendent_runtime::agent::{FrameworkAgentRuntime, RunContext};
use codypendent_runtime::build_checks::PriorBuild;
use sha2::{Digest, Sha256};
use tokio::io::AsyncReadExt;

pub(crate) async fn prepare(
    pool: &SqlitePool,
    artifacts: &ArtifactStore,
    runtime: &FrameworkAgentRuntime,
    context: &mut RunContext,
) {
    if context.mode != AgentMode::Build {
        return;
    }
    let run = context.run_id;
    let result = tokio::time::timeout(Duration::from_secs(30), async {
        if let Some((head, turns, launch)) = history(pool, artifacts, context).await? {
            runtime
                .inherit_build_tests(context, &head, turns, &launch)
                .await?;
        }
        anyhow::Ok(())
    })
    .await;
    if !matches!(result, Ok(Ok(()))) {
        tracing::debug!(%run, "could not prove inherited test ownership; protecting all tests");
    }
}

async fn history(
    pool: &SqlitePool,
    artifacts: &ArtifactStore,
    context: &RunContext,
) -> anyhow::Result<Option<(String, Vec<PriorBuild>, String)>> {
    let session = context.session_id;
    let run = context.run_id;
    // Never truncate the beginning of the chain: that could reclassify a
    // supplied file removed in an earlier turn as a newly created test.
    let prior: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT p.id, p.mode, p.state FROM events start
         JOIN events earlier ON earlier.session_id = start.session_id AND earlier.sequence < start.sequence
           AND json_extract(earlier.body, '$.type') = 'RunStarted'
         JOIN runs p ON p.id = json_extract(earlier.body, '$.run_id') AND p.session_id = start.session_id
         WHERE start.session_id = ? AND json_extract(start.body, '$.type') = 'RunStarted'
           AND json_extract(start.body, '$.run_id') = ? AND p.workspace_lease_id IS NOT NULL
         ORDER BY earlier.sequence LIMIT 33",
    ).bind(session.to_string()).bind(run.to_string()).fetch_all(pool).await?;
    if prior.is_empty() || prior.len() > 32 {
        return Ok(None);
    }
    let current = workspace(pool, session, run)
        .await?
        .context("missing current lease")?;
    ensure!(
        current.state == "active" && current.path == context.worktree,
        "inactive Build workspace"
    );
    let repository = current.repository.canonicalize()?;
    let mut turns = Vec::new();
    let mut head = None;
    let mut remaining: u64 = 32 * 1024 * 1024;
    for (id, mode, state) in prior {
        let previous: RunId = id.parse()?;
        let lease = workspace(pool, session, previous)
            .await?
            .context("missing previous lease")?;
        ensure!(
            lease.repository.canonicalize()? == repository,
            "different checkout"
        );
        if mode != "Build" {
            // Ask can replay a read-only snapshot, but it cannot establish authorship.
            // Its input/output must still match across the two Build handoffs.
            ensure!(mode == "Ask", "unknown workspace mode");
            continue;
        }
        ensure!(
            matches!(state.as_str(), "Completed" | "Failed"),
            "unfinished Build"
        );
        let start = launch_checkpoint(pool, previous)
            .await?
            .context("missing launch checkpoint")?;
        let end = saved_snapshot(pool, previous, &repository)
            .await?
            .context("missing handoff")?;
        ensure!(
            start.repository_path.canonicalize()? == repository
                && start.worktree_path == lease.path
                && end.worktree_path == lease.path,
            "checkpoint does not belong to the leased checkout"
        );
        head.get_or_insert(start.base_commit);
        let patches: Vec<String> = sqlx::query_scalar(
            "SELECT json_extract(body, '$.artifact') FROM events WHERE session_id = ?
             AND json_extract(body, '$.run_id') = ? AND json_extract(body, '$.type') = 'PatchProposed' LIMIT 2",
        ).bind(session.to_string()).bind(&id).fetch_all(pool).await?;
        let mut patch = Vec::new();
        if let Some(artifact) = patches.first() {
            ensure!(patches.len() == 1, "ambiguous patch identity");
            let artifact: ArtifactRef = serde_json::from_str(artifact)?;
            ensure!(
                artifact.media_type == "text/x-diff" && artifact.byte_length <= remaining,
                "unsupported patch"
            );
            let owned: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM artifacts WHERE id = ? AND sha256 = ?
                 AND json_extract(provenance_json, '$.source.kind') = 'tool_output'
                 AND json_extract(provenance_json, '$.source.tool') IN ('acp.agent', 'git.diff')
                 AND json_extract(provenance_json, '$.source.run_id') = ?)",
            )
            .bind(artifact.id.to_string())
            .bind(&artifact.sha256)
            .bind(&id)
            .fetch_one(pool)
            .await?;
            ensure!(owned, "unattributed review artifact");
            artifacts
                .open_regular(pool, artifact.id)
                .await?
                .take(artifact.byte_length + 1)
                .read_to_end(&mut patch)
                .await?;
            ensure!(
                patch.len() as u64 == artifact.byte_length
                    && hex::encode(Sha256::digest(&patch)) == artifact.sha256,
                "review artifact mismatch"
            );
            remaining -= artifact.byte_length;
        }
        turns.push(PriorBuild {
            launch: launch_review_tree(pool, previous, &context.worktree).await?,
            terminal: end.commit_sha,
            patch,
        });
    }
    let Some(head) = head else {
        return Ok(None);
    };
    let launch = launch_review_tree(pool, run, &context.worktree).await?;
    Ok(Some((head, turns, launch)))
}
