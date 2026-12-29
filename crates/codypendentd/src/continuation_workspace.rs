//! Immutable handoff between a session's isolated run workspaces.

pub(crate) mod test_sources;

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{bail, Context};
use codypendent_daemon::unified_exec::UnifiedExecManager;
use codypendent_daemon::worktrees::{
    checkpoint_ref, create_workspace_snapshot, fetch_run_checkpoint, insert_checkpoint,
    RunCheckpoint,
};
use codypendent_protocol::{CheckpointId, CheckpointKind, RunId, SessionId};
use sqlx::SqlitePool;

// Zero is an internal handoff snapshot; user-visible turn checkpoints start at one.
pub(crate) const TERMINAL_WORKSPACE_SNAPSHOT_ORDINAL: u32 = 0;

struct Workspace {
    lease: String,
    repository: PathBuf,
    path: PathBuf,
    state: String,
    base: String,
    branch_deleted: Option<String>,
}

type WorkspaceRow = (
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

async fn workspace(
    pool: &SqlitePool,
    session: SessionId,
    run: RunId,
) -> anyhow::Result<Option<Workspace>> {
    let row: Option<WorkspaceRow> = sqlx::query_as(
        "SELECT r.workspace_lease_id, l.owner_run_id, l.repository_path, l.worktree_path, l.state, l.base_commit, l.branch_deleted_at \
         FROM runs r LEFT JOIN workspace_leases l ON l.id = r.workspace_lease_id \
         WHERE r.id = ? AND r.session_id = ?",
    )
    .bind(run.to_string())
    .bind(session.to_string())
    .fetch_optional(pool)
    .await?;
    let Some((Some(lease), owner, repository, path, state, base, branch_deleted)) = row else {
        return Ok(None);
    };
    if owner != Some(run.to_string()) {
        bail!("continuation workspace lease does not belong to run {run}");
    }
    Ok(Some(Workspace {
        lease,
        repository: PathBuf::from(repository.context("workspace repository missing")?),
        path: PathBuf::from(path.context("workspace path missing")?),
        state: state.context("workspace lease state missing")?,
        base: base.context("workspace base commit missing")?,
        branch_deleted,
    }))
}

pub(crate) async fn capture_terminal(
    pool: &SqlitePool,
    session: SessionId,
    run: RunId,
    processes: Option<&UnifiedExecManager>,
) -> anyhow::Result<()> {
    let Some(workspace) = workspace(pool, session, run).await? else {
        return Ok(());
    };
    if fetch_run_checkpoint(pool, run, TERMINAL_WORKSPACE_SNAPSHOT_ORDINAL)
        .await?
        .is_some()
    {
        return Ok(());
    }
    validate_workspace(&workspace).await?;
    if let Some(processes) = processes {
        processes.terminate_under_and_wait(&workspace.path).await?;
    }
    tokio::time::timeout(
        Duration::from_secs(30),
        create_workspace_snapshot(
            pool,
            &workspace.repository,
            &workspace.path,
            run,
            TERMINAL_WORKSPACE_SNAPSHOT_ORDINAL,
        ),
    )
    .await
    .context("timed out saving the run's continuation workspace")??;
    Ok(())
}

async fn git_common_dir(path: &Path) -> anyhow::Result<PathBuf> {
    Ok(tokio::fs::canonicalize(
        git_text(
            path,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        )
        .await?,
    )
    .await?)
}

async fn git_text(path: &Path, args: &[&str]) -> anyhow::Result<String> {
    let output = tokio::time::timeout(
        Duration::from_secs(10),
        tokio::process::Command::new("git")
            .current_dir(path)
            .args(args)
            .kill_on_drop(true)
            .output(),
    )
    .await
    .context("timed out validating continuation workspace")??;
    if !output.status.success() {
        bail!("continuation workspace Git metadata is unavailable")
    }
    Ok(String::from_utf8(output.stdout)?.trim().to_string())
}

async fn validate_workspace(workspace: &Workspace) -> anyhow::Result<()> {
    let repository = tokio::fs::canonicalize(&workspace.repository).await?;
    let path = tokio::fs::canonicalize(&workspace.path).await?;
    if path.starts_with(&repository)
        || git_common_dir(&path).await? != git_common_dir(&repository).await?
    {
        bail!("continuation workspace is not an isolated checkout of its recorded repository");
    }
    // HEAD is deliberately unconstrained: checking out a feature branch or a
    // detached commit inside its own sandboxed worktree is normal agent work,
    // and the lease table (checked by `workspace`) already binds this path to
    // this run. The snapshot records whatever the run actually left checked
    // out; requiring `refs/heads/codypendent/run-<id>` here turned that routine
    // action into a session-wide continuation failure.
    let listing = git_text(&repository, &["worktree", "list", "--porcelain", "-z"]).await?;
    if !listing.split('\0').any(|line| {
        line.strip_prefix("worktree ")
            .is_some_and(|registered| Path::new(registered) == path)
    }) {
        bail!("continuation workspace is not registered with its repository");
    }
    Ok(())
}

async fn capture_released(
    pool: &SqlitePool,
    session: SessionId,
    run: RunId,
    workspace: &Workspace,
) -> anyhow::Result<()> {
    if workspace.path.exists() {
        return capture_terminal(pool, session, run, None).await;
    }
    let exported: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM artifacts WHERE json_extract(provenance_json, '$.source.kind') = 'system' \
         AND json_extract(provenance_json, '$.source.detail') = ?)",
    ).bind(format!("worktree-release:{}", workspace.lease)).fetch_one(pool).await?;
    if workspace.branch_deleted.is_none() || exported {
        bail!("previous workspace is missing; its saved work must be recovered before continuing");
    }
    let reference = checkpoint_ref(run, TERMINAL_WORKSPACE_SNAPSHOT_ORDINAL);
    git_text(
        &workspace.repository,
        &["update-ref", &reference, &workspace.base],
    )
    .await?;
    insert_checkpoint(
        pool,
        &RunCheckpoint {
            id: CheckpointId::new(),
            run_id: run,
            ordinal: TERMINAL_WORKSPACE_SNAPSHOT_ORDINAL,
            kind: CheckpointKind::Commit,
            commit_sha: workspace.base.clone(),
            base_commit: workspace.base.clone(),
            worktree_path: workspace.path.clone(),
            repository_path: workspace.repository.clone(),
            created_at: chrono::Utc::now(),
        },
    )
    .await?;
    Ok(())
}

async fn saved_snapshot(
    pool: &SqlitePool,
    run: RunId,
    repository: &Path,
) -> anyhow::Result<Option<RunCheckpoint>> {
    let snapshot = fetch_run_checkpoint(pool, run, TERMINAL_WORKSPACE_SNAPSHOT_ORDINAL).await?;
    if let Some(snapshot) = &snapshot {
        if tokio::fs::canonicalize(&snapshot.repository_path).await? != repository {
            bail!("previous workspace snapshot belongs to another repository");
        }
        if !matches!(
            snapshot.kind,
            CheckpointKind::Commit | CheckpointKind::Stash
        ) {
            bail!("previous workspace snapshot has an unsupported kind");
        }
    }
    Ok(snapshot)
}

/// Replay the previous run's immutable snapshot, ahead of the original fork seed.
pub(crate) async fn previous_snapshot(
    pool: &SqlitePool,
    run: RunId,
    repository: &Path,
) -> anyhow::Result<Option<RunCheckpoint>> {
    let prior: Option<(String, String)> = sqlx::query_as(
        "SELECT p.id, p.session_id FROM runs current \
         JOIN events current_start ON current_start.session_id = current.session_id \
             AND json_extract(current_start.body, '$.type') = 'RunStarted' \
             AND json_extract(current_start.body, '$.run_id') = current.id \
         JOIN events prior_start ON prior_start.session_id = current.session_id \
             AND prior_start.sequence < current_start.sequence \
             AND json_extract(prior_start.body, '$.type') = 'RunStarted' \
         JOIN runs p ON p.id = json_extract(prior_start.body, '$.run_id') AND p.session_id = current.session_id \
         WHERE current.id = ? AND p.workspace_lease_id IS NOT NULL \
         ORDER BY prior_start.sequence DESC LIMIT 1",
    )
    .bind(run.to_string())
    .fetch_optional(pool)
    .await?;
    let Some((prior, session)) = prior else {
        return Ok(None);
    };
    let prior: RunId = prior.parse()?;
    let session: SessionId = session.parse()?;
    let requested = tokio::fs::canonicalize(repository).await?;
    let previous = workspace(pool, session, prior)
        .await?
        .context("previous workspace is missing")?;
    if tokio::fs::canonicalize(&previous.repository).await? != requested {
        return Ok(None);
    }
    for _ in 0..50 {
        let completed: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM events WHERE session_id = ? \
             AND json_extract(body, '$.type') = 'RunCompleted' AND json_extract(body, '$.run_id') = ?)",
        )
        .bind(session.to_string())
        .bind(prior.to_string())
        .fetch_one(pool)
        .await?;
        if !completed {
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        }
        if let Some(snapshot) = saved_snapshot(pool, prior, &requested).await? {
            return Ok(Some(snapshot));
        }
        let retained = workspace(pool, session, prior)
            .await?
            .context("previous workspace is missing")?;
        if retained.state == "released" {
            capture_released(pool, session, prior, &retained).await?;
            return Ok(Some(
                saved_snapshot(pool, prior, &requested)
                    .await?
                    .context("previous terminal workspace snapshot missing")?,
            ));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    bail!("previous run's workspace is still closing; retry after it finishes")
}

#[cfg(test)]
mod tests {
    use super::*;
    use codypendent_daemon::artifacts::{ArtifactStore, Provenance};
    use codypendent_daemon::worktrees::WorktreeManager;
    use codypendent_daemon::{ledger, projections};
    use codypendent_protocol::{Actor, DataClassification, EventBody, RunDisposition, RunState};

    struct Fixture {
        _temp: tempfile::TempDir,
        pool: SqlitePool,
        artifacts: ArtifactStore,
        repository: PathBuf,
        session: SessionId,
    }

    fn git(path: &Path, args: &[&str]) -> String {
        let output = std::process::Command::new("git")
            .current_dir(path)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim().to_string()
    }

    fn init_repository(path: &Path) {
        std::fs::create_dir_all(path).unwrap();
        git(path, &["init", "-q"]);
        git(path, &["config", "user.email", "test@codypendent.dev"]);
        git(path, &["config", "user.name", "Codypendent Test"]);
        git(path, &["config", "commit.gpgsign", "false"]);
        std::fs::write(path.join("README.md"), "base\n").unwrap();
        std::fs::write(path.join("deleted.txt"), "delete me\n").unwrap();
        git(path, &["add", "."]);
        git(path, &["commit", "-qm", "base"]);
    }

    impl Fixture {
        async fn new() -> Self {
            let temp = tempfile::tempdir().unwrap();
            let repository = temp.path().join("repo 工作 répertoire space");
            init_repository(&repository);
            let pool = codypendent_daemon::db::open_database(&temp.path().join("db.sqlite"))
                .await
                .unwrap();
            let session = SessionId::new();
            let now = chrono::Utc::now().to_rfc3339();
            sqlx::query("INSERT INTO sessions (id, title, created_at, updated_at) VALUES (?, 'continuation', ?, ?)")
                .bind(session.to_string()).bind(&now).bind(&now).execute(&pool).await.unwrap();
            let artifacts = ArtifactStore::new(temp.path().join("artifacts"));
            Self {
                _temp: temp,
                pool,
                artifacts,
                repository,
                session,
            }
        }

        async fn run(&self) -> RunId {
            self.run_in_mode(codypendent_protocol::AgentMode::Build)
                .await
        }

        async fn run_in_mode(&self, mode: codypendent_protocol::AgentMode) -> RunId {
            let run = RunId::new();
            projections::insert_run(
                &self.pool,
                run,
                self.session,
                "continue coding",
                mode,
                "hosted-default",
                "{}",
            )
            .await
            .unwrap();
            ledger::append_next_event(
                &self.pool,
                self.session,
                &Actor::System,
                &EventBody::RunStarted {
                    run_id: run,
                    objective: "continue coding".into(),
                    mode,
                },
                chrono::Utc::now(),
            )
            .await
            .unwrap();
            run
        }

        async fn bind(&self, run: RunId, writing: bool) -> crate::executor::WorktreeBinding {
            crate::executor::bind_run_worktree(
                &self.pool,
                &self.artifacts,
                &WorktreeManager::new(),
                run,
                writing,
                &self.repository,
            )
            .await
            .unwrap()
        }

        async fn finish(&self, run: RunId) {
            capture_terminal(&self.pool, self.session, run, None)
                .await
                .unwrap();
            self.complete(run, RunDisposition::Completed { summary: None })
                .await;
        }

        async fn release(&self, binding: &crate::executor::WorktreeBinding) {
            crate::executor::release_run_worktree(
                &self.pool,
                &self.artifacts,
                &WorktreeManager::new(),
                binding,
            )
            .await;
        }

        async fn complete(&self, run: RunId, disposition: RunDisposition) {
            let chronicle = self
                .artifacts
                .put(
                    &self.pool,
                    "application/json",
                    DataClassification::Internal,
                    Provenance::system("test-chronicle"),
                    b"{}",
                )
                .await
                .unwrap();
            let state = match &disposition {
                RunDisposition::Completed { .. } => RunState::Completed,
                RunDisposition::Failed { .. } => RunState::Failed,
                RunDisposition::Cancelled { .. } => RunState::Cancelled,
                _ => unreachable!(),
            };
            ledger::append_run_terminal(
                &self.pool,
                self.session,
                &Actor::System,
                state,
                &EventBody::RunCompleted {
                    run_id: run,
                    disposition,
                    chronicle,
                },
                chrono::Utc::now(),
            )
            .await
            .unwrap();
        }
    }

    #[tokio::test]
    async fn continuation_replays_commits_dirty_and_untracked_files_into_a_fresh_lease() {
        let fixture = Fixture::new().await;
        let first = fixture.run().await;
        let original = fixture.bind(first, true).await;
        std::fs::write(original.worktree.join("README.md"), "committed\n").unwrap();
        git(&original.worktree, &["add", "README.md"]);
        git(&original.worktree, &["commit", "-qm", "first run commit"]);
        let committed = git(&original.worktree, &["rev-parse", "HEAD"]);
        std::fs::write(
            original.worktree.join("README.md"),
            "committed plus dirty\n",
        )
        .unwrap();
        std::fs::remove_file(original.worktree.join("deleted.txt")).unwrap();
        std::fs::write(original.worktree.join("new.bin"), b"\0\xffnew\n").unwrap();
        std::fs::write(original.worktree.join("empty.txt"), b"").unwrap();
        capture_terminal(&fixture.pool, fixture.session, first, None)
            .await
            .unwrap();
        fixture
            .complete(first, RunDisposition::Completed { summary: None })
            .await;
        // The terminal event is visible before release. Later directory changes
        // must not affect the immutable handoff or force reuse of its active lease.
        std::fs::write(original.worktree.join("README.md"), "after snapshot\n").unwrap();
        let second = fixture.run().await;
        let next = fixture.bind(second, true).await;
        assert_ne!(original.worktree, next.worktree);
        assert_ne!(original.lease, next.lease);
        assert_eq!(git(&next.worktree, &["rev-parse", "HEAD"]), committed);
        assert_eq!(
            std::fs::read_to_string(next.worktree.join("README.md")).unwrap(),
            "committed plus dirty\n"
        );
        assert_eq!(
            std::fs::read(next.worktree.join("new.bin")).unwrap(),
            b"\0\xffnew\n"
        );
        assert!(next.worktree.join("empty.txt").is_file());
        assert!(!next.worktree.join("deleted.txt").exists());
        assert_eq!(
            std::fs::read_to_string(fixture.repository.join("README.md")).unwrap(),
            "base\n"
        );
        assert!(!fixture.repository.join("new.bin").exists());
    }

    #[tokio::test]
    async fn continuation_preserves_distinct_staged_and_working_contents() {
        let fixture = Fixture::new().await;
        let first = fixture.run().await;
        let original = fixture.bind(first, true).await;
        let worktree = &original.worktree;
        std::fs::write(worktree.join("README.md"), "staged version\n").unwrap();
        std::fs::write(worktree.join("only-in-index"), b"\0\xff").unwrap();
        git(worktree, &["add", "README.md", "only-in-index"]);
        std::fs::write(worktree.join("README.md"), "working version\n").unwrap();
        std::fs::remove_file(worktree.join("only-in-index")).unwrap();
        git(worktree, &["rm", "deleted.txt"]);
        std::fs::write(worktree.join("deleted.txt"), "untracked replacement\n").unwrap();
        git(worktree, &["update-index", "--split-index"]);
        let staged = git(worktree, &["write-tree"]);
        let status = git(worktree, &["status", "--porcelain=v1"]);

        capture_terminal(&fixture.pool, fixture.session, first, None)
            .await
            .unwrap();
        fixture
            .complete(first, RunDisposition::Cancelled { reason: None })
            .await;
        let next = fixture.bind(fixture.run().await, true).await;
        assert_eq!(git(&next.worktree, &["write-tree"]), staged);
        assert_eq!(git(&next.worktree, &["status", "--porcelain=v1"]), status);
        assert_eq!(
            git(&next.worktree, &["show", ":README.md"]),
            "staged version"
        );
        assert_eq!(
            std::fs::read(next.worktree.join("README.md")).unwrap(),
            b"working version\n"
        );
        assert_eq!(
            std::fs::read(next.worktree.join("deleted.txt")).unwrap(),
            b"untracked replacement\n"
        );
        assert!(!next.worktree.join("only-in-index").exists());
        assert_eq!(git(worktree, &["write-tree"]), staged);
    }

    #[tokio::test]
    async fn interrupted_merge_carries_conflict_markers_and_unrelated_staging() {
        let fixture = Fixture::new().await;
        let first = fixture.run().await;
        let original = fixture.bind(first, true).await;
        let worktree = &original.worktree;
        let branch = git(worktree, &["branch", "--show-current"]);
        git(worktree, &["checkout", "-qb", "other"]);
        std::fs::write(worktree.join("README.md"), "other branch\n").unwrap();
        git(worktree, &["commit", "-qam", "other"]);
        git(worktree, &["checkout", "-q", &branch]);
        std::fs::write(worktree.join("README.md"), "run branch\n").unwrap();
        git(worktree, &["commit", "-qam", "run"]);
        let merged = std::process::Command::new("git")
            .args(["merge", "other"])
            .current_dir(worktree)
            .output()
            .unwrap();
        assert_eq!(merged.status.code(), Some(1));
        let markers = std::fs::read(worktree.join("README.md")).unwrap();
        std::fs::write(worktree.join("deleted.txt"), "staged only\n").unwrap();
        git(worktree, &["add", "deleted.txt"]);
        std::fs::write(worktree.join("deleted.txt"), "working version\n").unwrap();

        capture_terminal(&fixture.pool, fixture.session, first, None)
            .await
            .unwrap();
        fixture
            .complete(first, RunDisposition::Cancelled { reason: None })
            .await;
        let next = fixture.bind(fixture.run().await, true).await;
        assert_eq!(
            std::fs::read(next.worktree.join("README.md")).unwrap(),
            markers
        );
        assert_eq!(
            git(&next.worktree, &["show", ":deleted.txt"]),
            "staged only"
        );
        assert_eq!(
            std::fs::read(next.worktree.join("deleted.txt")).unwrap(),
            b"working version\n"
        );
        assert!(!git(worktree, &["ls-files", "--unmerged"]).is_empty());
    }

    #[tokio::test]
    async fn checkpoint_restore_preserves_staging_and_rolls_back_on_ignored_file_collision() {
        use codypendent_daemon::worktrees::restore_checkpoint_transactional;

        let fixture = Fixture::new().await;
        let run = fixture.run().await;
        let source = fixture.bind(run, true).await;
        std::fs::write(source.worktree.join("README.md"), "staged answer\n").unwrap();
        git(&source.worktree, &["add", "README.md"]);
        std::fs::write(source.worktree.join("README.md"), "working answer\n").unwrap();
        std::fs::write(source.worktree.join("extra.txt"), "saved content\n").unwrap();
        capture_terminal(&fixture.pool, fixture.session, run, None)
            .await
            .unwrap();
        let mut checkpoint =
            fetch_run_checkpoint(&fixture.pool, run, TERMINAL_WORKSPACE_SNAPSHOT_ORDINAL)
                .await
                .unwrap()
                .unwrap();
        let destination = fixture._temp.path().join("restore");
        git(
            &fixture.repository,
            &[
                "worktree",
                "add",
                "--detach",
                destination.to_str().unwrap(),
                &checkpoint.base_commit,
            ],
        );
        checkpoint.worktree_path = destination.clone();
        std::fs::write(
            fixture.repository.join(".git/info/exclude"),
            "extra.txt\nignored.log\n",
        )
        .unwrap();
        std::fs::write(destination.join("extra.txt"), "local ignored file\n").unwrap();
        std::fs::write(destination.join("README.md"), "local staging\n").unwrap();
        git(&destination, &["add", "README.md"]);
        std::fs::write(destination.join("README.md"), "local working edit\n").unwrap();

        assert!(restore_checkpoint_transactional(&checkpoint).await.is_err());
        assert_eq!(
            std::fs::read(destination.join("extra.txt")).unwrap(),
            b"local ignored file\n"
        );
        assert_eq!(git(&destination, &["show", ":README.md"]), "local staging");
        assert_eq!(
            std::fs::read(destination.join("README.md")).unwrap(),
            b"local working edit\n"
        );

        std::fs::remove_file(destination.join("extra.txt")).unwrap();
        std::fs::write(destination.join("ignored.log"), "keep\n").unwrap();
        restore_checkpoint_transactional(&checkpoint).await.unwrap();
        assert_eq!(
            std::fs::read(destination.join("extra.txt")).unwrap(),
            b"saved content\n"
        );
        assert_eq!(git(&destination, &["show", ":README.md"]), "staged answer");
        assert_eq!(
            std::fs::read(destination.join("README.md")).unwrap(),
            b"working answer\n"
        );
        assert_eq!(
            std::fs::read(destination.join("ignored.log")).unwrap(),
            b"keep\n"
        );
    }

    #[tokio::test]
    async fn an_agent_checked_out_branch_still_snapshots_and_continues() {
        // The run checked out its own feature branch inside the sandboxed
        // worktree — normal agent work. The terminal snapshot must record what
        // is actually there, and the follow-up run must materialise from it
        // instead of failing the session's continuations forever.
        let fixture = Fixture::new().await;
        let first = fixture.run().await;
        let original = fixture.bind(first, true).await;
        git(
            &original.worktree,
            &["checkout", "-q", "-b", "agent-feature"],
        );
        std::fs::write(
            original.worktree.join("feature.txt"),
            "work done on the agent branch\n",
        )
        .unwrap();
        git(&original.worktree, &["add", "feature.txt"]);
        git(
            &original.worktree,
            &["commit", "-qm", "agent branch commit"],
        );
        let branch_head = git(&original.worktree, &["rev-parse", "HEAD"]);

        capture_terminal(&fixture.pool, fixture.session, first, None)
            .await
            .expect("a foreign branch in the run's own worktree still snapshots");
        fixture
            .complete(first, RunDisposition::Completed { summary: None })
            .await;

        let second = fixture.run().await;
        let next = fixture.bind(second, true).await;
        assert_eq!(
            git(&next.worktree, &["rev-parse", "HEAD"]),
            branch_head,
            "the follow-up continues from the branch state the run left behind"
        );
        assert_eq!(
            std::fs::read_to_string(next.worktree.join("feature.txt")).unwrap(),
            "work done on the agent branch\n"
        );
    }

    #[tokio::test]
    async fn failed_and_cancelled_edits_are_visible_to_read_only_continuations() {
        for disposition in [
            RunDisposition::Failed {
                reason: "interrupted".into(),
                error: None,
            },
            RunDisposition::Cancelled { reason: None },
        ] {
            let fixture = Fixture::new().await;
            let first = fixture.run().await;
            let original = fixture.bind(first, true).await;
            std::fs::write(original.worktree.join("partial.txt"), "keep partial work\n").unwrap();
            capture_terminal(&fixture.pool, fixture.session, first, None)
                .await
                .unwrap();
            fixture.complete(first, disposition).await;
            let second = fixture.run().await;
            let read_only = fixture.bind(second, false).await;
            assert!(read_only.lease.is_some());
            assert_ne!(read_only.worktree, original.worktree);
            assert_eq!(
                std::fs::read_to_string(read_only.worktree.join("partial.txt")).unwrap(),
                "keep partial work\n"
            );
        }
    }

    #[tokio::test]
    async fn read_only_replays_do_not_retain_duplicate_dirty_worktrees() {
        let fixture = Fixture::new().await;
        let first = fixture.run().await;
        let original = fixture.bind(first, true).await;
        std::fs::write(original.worktree.join("README.md"), "staged\n").unwrap();
        git(&original.worktree, &["add", "README.md"]);
        std::fs::write(original.worktree.join("README.md"), "working\n").unwrap();
        std::fs::write(original.worktree.join("new.txt"), "new\n").unwrap();
        fixture.finish(first).await;
        fixture.release(&original).await;

        for mode in [
            codypendent_protocol::AgentMode::Ask,
            codypendent_protocol::AgentMode::Plan,
        ] {
            let run = fixture.run_in_mode(mode).await;
            let replay = fixture.bind(run, false).await;
            assert_eq!(git(&replay.worktree, &["show", ":README.md"]), "staged");
            fixture.finish(run).await;
            fixture.release(&replay).await;
            assert!(!replay.worktree.exists());
        }

        assert!(original.worktree.exists());
        let next = fixture.bind(fixture.run().await, true).await;
        assert_eq!(git(&next.worktree, &["show", ":README.md"]), "staged");
        assert_eq!(
            std::fs::read(next.worktree.join("README.md")).unwrap(),
            b"working\n"
        );
        assert_eq!(
            std::fs::read(next.worktree.join("new.txt")).unwrap(),
            b"new\n"
        );
    }

    #[tokio::test]
    async fn read_only_replay_preserves_late_changes_to_index_or_files() {
        let fixture = Fixture::new().await;
        let first = fixture.run().await;
        let original = fixture.bind(first, true).await;
        std::fs::write(original.worktree.join("README.md"), "edit\n").unwrap();
        fixture.finish(first).await;
        for staged in [true, false] {
            let run = fixture
                .run_in_mode(codypendent_protocol::AgentMode::Ask)
                .await;
            let replay = fixture.bind(run, false).await;
            fixture.finish(run).await;
            if staged {
                git(&replay.worktree, &["add", "README.md"]);
            } else {
                std::fs::write(replay.worktree.join("personal.txt"), "new work\n").unwrap();
            }
            fixture.release(&replay).await;
            if staged {
                assert_eq!(git(&replay.worktree, &["show", ":README.md"]), "edit");
            } else {
                assert_eq!(
                    std::fs::read(replay.worktree.join("personal.txt")).unwrap(),
                    b"new work\n"
                );
            }
        }
    }

    #[tokio::test]
    async fn startup_releases_crashed_workspace_for_continuation_but_keeps_paused_lease() {
        let fixture = Fixture::new().await;
        let paths = codypendent_protocol::discovery::RuntimePaths::from_data_dir(
            fixture._temp.path().to_path_buf(),
        );
        paths.ensure_directories().unwrap();
        let first = fixture.run().await;
        let original = fixture.bind(first, true).await;
        std::fs::write(original.worktree.join("partial.txt"), "keep me\n").unwrap();
        projections::set_run_state(&fixture.pool, first, RunState::Paused)
            .await
            .unwrap();
        let report = codypendent_daemon::recovery::recover_on_startup(&fixture.pool, &paths)
            .await
            .unwrap();
        assert_eq!(report.preserved_paused, vec![first]);
        assert_eq!(fixture.bind(first, true).await.lease, original.lease);

        projections::set_run_state(&fixture.pool, first, RunState::Running)
            .await
            .unwrap();
        let report = codypendent_daemon::recovery::recover_on_startup(&fixture.pool, &paths)
            .await
            .unwrap();
        assert_eq!(report.failed_runs, vec![first]);
        let next = fixture.bind(fixture.run().await, true).await;
        assert_ne!(next.lease, original.lease);
        for path in [&original.worktree, &next.worktree] {
            assert_eq!(
                std::fs::read(path.join("partial.txt")).unwrap(),
                b"keep me\n"
            );
        }
    }

    #[tokio::test]
    async fn legacy_handoff_captures_only_a_released_retained_workspace() {
        let fixture = Fixture::new().await;
        let first = fixture.run().await;
        let original = fixture.bind(first, true).await;
        std::fs::write(original.worktree.join("legacy.txt"), "retained\n").unwrap();
        WorktreeManager::new()
            .release(
                &fixture.pool,
                &fixture.artifacts,
                original.lease.unwrap(),
                false,
            )
            .await
            .unwrap();
        let index_path = git(
            &original.worktree,
            &["rev-parse", "--path-format=absolute", "--git-path", "index"],
        );
        let index_before = std::fs::read(&index_path).unwrap();
        let head_before = git(&original.worktree, &["rev-parse", "HEAD"]);
        let base_index_path = git(
            &fixture.repository,
            &["rev-parse", "--path-format=absolute", "--git-path", "index"],
        );
        let base_index_before = std::fs::read(&base_index_path).unwrap();
        let base_head_before = git(&fixture.repository, &["rev-parse", "HEAD"]);
        fixture
            .complete(first, RunDisposition::Completed { summary: None })
            .await;
        let second = fixture.run().await;
        let next = fixture.bind(second, true).await;
        assert_eq!(
            std::fs::read_to_string(next.worktree.join("legacy.txt")).unwrap(),
            "retained\n"
        );
        assert_eq!(std::fs::read(index_path).unwrap(), index_before);
        assert_eq!(git(&original.worktree, &["rev-parse", "HEAD"]), head_before);
        assert_eq!(
            std::fs::read_to_string(original.worktree.join("legacy.txt")).unwrap(),
            "retained\n"
        );
        assert_eq!(std::fs::read(base_index_path).unwrap(), base_index_before);
        assert_eq!(
            git(&fixture.repository, &["rev-parse", "HEAD"]),
            base_head_before
        );
    }

    #[tokio::test]
    async fn another_session_or_repository_never_inherits_a_workspace() {
        let fixture = Fixture::new().await;
        let first = fixture.run().await;
        let original = fixture.bind(first, true).await;
        std::fs::write(original.worktree.join("private.txt"), "session work\n").unwrap();
        capture_terminal(&fixture.pool, fixture.session, first, None)
            .await
            .unwrap();
        fixture
            .complete(first, RunDisposition::Completed { summary: None })
            .await;
        let second = fixture.run().await;
        let other_repository = fixture._temp.path().join("other-repo");
        init_repository(&other_repository);
        assert!(previous_snapshot(&fixture.pool, second, &other_repository)
            .await
            .unwrap()
            .is_none());
        let other = Fixture::new().await;
        let other_run = other.run().await;
        // A distinct session in the SAME database has no previous workspace.
        let now = chrono::Utc::now().to_rfc3339();
        sqlx::query(
            "INSERT INTO sessions (id, title, created_at, updated_at) VALUES (?, 'other', ?, ?)",
        )
        .bind(other.session.to_string())
        .bind(&now)
        .bind(&now)
        .execute(&fixture.pool)
        .await
        .unwrap();
        projections::insert_run(
            &fixture.pool,
            other_run,
            other.session,
            "other",
            codypendent_protocol::AgentMode::Build,
            "hosted-default",
            "{}",
        )
        .await
        .unwrap();
        assert!(
            previous_snapshot(&fixture.pool, other_run, &fixture.repository)
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn a_forks_later_run_uses_its_own_latest_snapshot() {
        let fixture = Fixture::new().await;
        let base = git(&fixture.repository, &["rev-parse", "HEAD"]);
        sqlx::query("UPDATE sessions SET fork_base_commit = ?, fork_checkpoint_sha = ?, fork_checkpoint_kind = 'commit' WHERE id = ?").bind(&base).bind(&base).bind(fixture.session.to_string()).execute(&fixture.pool).await.unwrap();
        let first = fixture.run().await;
        let original = fixture.bind(first, false).await;
        assert_ne!(original.worktree, fixture.repository);
        std::fs::write(
            original.worktree.join("fork-progress.txt"),
            "own progress\n",
        )
        .unwrap();
        capture_terminal(&fixture.pool, fixture.session, first, None)
            .await
            .unwrap();
        fixture
            .complete(first, RunDisposition::Completed { summary: None })
            .await;
        let second = fixture.run().await;
        let next = fixture.bind(second, true).await;
        assert_eq!(
            std::fs::read_to_string(next.worktree.join("fork-progress.txt")).unwrap(),
            "own progress\n"
        );
    }

    #[tokio::test]
    async fn a_clean_removed_legacy_workspace_replays_its_recorded_base() {
        let fixture = Fixture::new().await;
        let first = fixture.run().await;
        let original = fixture.bind(first, true).await;
        let base = git(&original.worktree, &["rev-parse", "HEAD"]);
        WorktreeManager::new()
            .release(
                &fixture.pool,
                &fixture.artifacts,
                original.lease.unwrap(),
                false,
            )
            .await
            .unwrap();
        assert!(!original.worktree.exists());
        fixture
            .complete(first, RunDisposition::Completed { summary: None })
            .await;
        std::fs::write(fixture.repository.join("later.txt"), "later base commit\n").unwrap();
        git(&fixture.repository, &["add", "later.txt"]);
        git(&fixture.repository, &["commit", "-qm", "later base change"]);
        let second = fixture.run().await;
        let next = fixture.bind(second, false).await;
        assert_eq!(git(&next.worktree, &["rev-parse", "HEAD"]), base);
        assert!(!next.worktree.join("later.txt").exists());
    }

    #[tokio::test]
    async fn corrupted_or_missing_legacy_workspaces_fail_closed() {
        let fixture = Fixture::new().await;
        let first = fixture.run().await;
        let original = fixture.bind(first, true).await;
        sqlx::query("UPDATE workspace_leases SET worktree_path = ? WHERE id = ?")
            .bind(fixture.repository.to_string_lossy().as_ref())
            .bind(original.lease.unwrap().to_string())
            .execute(&fixture.pool)
            .await
            .unwrap();
        let error = capture_terminal(&fixture.pool, fixture.session, first, None)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("not an isolated checkout"));
        assert!(
            fetch_run_checkpoint(&fixture.pool, first, TERMINAL_WORKSPACE_SNAPSHOT_ORDINAL)
                .await
                .unwrap()
                .is_none()
        );
        sqlx::query(
            "UPDATE workspace_leases SET worktree_path = ?, state = 'released' WHERE id = ?",
        )
        .bind(original.worktree.to_string_lossy().as_ref())
        .bind(original.lease.unwrap().to_string())
        .execute(&fixture.pool)
        .await
        .unwrap();
        std::fs::remove_dir_all(&original.worktree).unwrap();
        fixture
            .complete(first, RunDisposition::Completed { summary: None })
            .await;
        let second = fixture.run().await;
        let error = previous_snapshot(&fixture.pool, second, &fixture.repository)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("previous workspace is missing"));
    }
    async fn test_baseline(
        f: &Fixture,
        run: RunId,
        tree: &Path,
    ) -> codypendent_runtime::build_checks::Baseline {
        use codypendent_daemon::{
            approvals::ApprovalBroker, policy::PolicyEngine, subscriptions::SubscriptionHub,
        };
        use codypendent_runtime::{
            agent::{FrameworkAgentRuntime, RunContext},
            models::ModelRegistry,
        };
        let broker = ApprovalBroker::new();
        let journal = crate::executor::run_journal(&f.pool, &broker);
        let runtime = FrameworkAgentRuntime::new(
            ModelRegistry::new(Vec::new()),
            PolicyEngine::with_defaults(),
            broker,
            SubscriptionHub::new(),
            journal,
            crate::executor::artifact_sink(&f.pool, f.artifacts.clone()),
        );
        let mut context = RunContext::new(
            f.session,
            run,
            "Continue and add regression tests",
            codypendent_protocol::AgentMode::Build,
            tree,
            tree,
        );
        test_sources::prepare(&f.pool, &f.artifacts, &runtime, &mut context).await;
        runtime.build_baseline(&context).await
    }

    #[tokio::test]
    async fn inherited_tests_require_exact_review_history_and_unchanged_launch_bytes() {
        use codypendent_daemon::worktrees::{
            create_run_checkpoint, launch_review_tree, working_review_tree,
        };
        use codypendent_runtime::build_checks::VerificationStatus::{Failed, Verified};
        let f = Fixture::new().await;
        let original = "def test_owner():\n    assert 1\n";
        let edit = "def test_owner():\n    assert 2\n";
        let latest = "def test_owner():\n    assert 3\n";
        std::fs::write(f.repository.join("test_project.py"), original).unwrap();
        git(&f.repository, &["add", "test_project.py"]);
        git(&f.repository, &["commit", "-qm", "supplied"]);
        for turn in 1..=3 {
            let run = f.run().await;
            let binding = f.bind(run, true).await;
            let root = &binding.worktree;
            let added = root.join("test_added.py");
            if turn == 1 {
                // Include an untracked user-supplied test in the initial snapshot.
                std::fs::write(root.join("test_local.py"), original).unwrap();
            }
            create_run_checkpoint(&f.pool, &f.repository, root, run, 1)
                .await
                .unwrap();
            let baseline = test_baseline(&f, run, root).await;
            if turn == 3 {
                for name in ["test_local.py", "test_project.py"] {
                    let file = root.join(name);
                    std::fs::write(&file, edit).unwrap();
                    assert_eq!(baseline.verify(root), Failed, "protect {name}");
                    std::fs::write(file, original).unwrap();
                }
                std::fs::write(&added, latest).unwrap();
                assert_eq!(baseline.verify(root), Verified);
                // Unreviewed bytes at capture cannot inherit an earlier exemption.
                let dirty = test_baseline(&f, run, root).await;
                std::fs::write(&added, edit).unwrap();
                assert_eq!(dirty.verify(root), Failed);
                sqlx::query("UPDATE artifacts SET provenance_json = '{}' WHERE json_extract(provenance_json, '$.source.tool') = 'acp.agent'")
                    .execute(&f.pool).await.unwrap();
                let missing = test_baseline(&f, run, root).await;
                std::fs::write(&added, latest).unwrap();
                assert_eq!(missing.verify(root), Failed);
                break;
            }
            let launch = launch_review_tree(&f.pool, run, root).await.unwrap();
            std::fs::write(&added, if turn == 1 { original } else { edit }).unwrap();
            assert_eq!(baseline.verify(root), Verified, "turn {turn}");
            let terminal = working_review_tree(root).await.unwrap();
            let patch = std::process::Command::new("git")
                .current_dir(root)
                .args(["diff", "--binary", &launch, &terminal, "--"])
                .output()
                .unwrap();
            assert!(patch.status.success() && !patch.stdout.is_empty());
            let artifact = f
                .artifacts
                .put(
                    &f.pool,
                    "text/x-diff",
                    DataClassification::Internal,
                    Provenance::tool_output(if turn == 1 { "acp.agent" } else { "git.diff" }, run),
                    &patch.stdout,
                )
                .await
                .unwrap();
            ledger::append_next_event(
                &f.pool,
                f.session,
                &Actor::System,
                &EventBody::PatchProposed {
                    run_id: run,
                    changeset_id: codypendent_protocol::ChangeSetId::new(),
                    artifact,
                    files: vec!["test_added.py".to_string()],
                    additions: 1,
                    deletions: 0,
                    preview: String::new(),
                    preview_truncated: true,
                },
                chrono::Utc::now(),
            )
            .await
            .unwrap();
            capture_terminal(&f.pool, f.session, run, None)
                .await
                .unwrap();
            f.complete(
                run,
                if turn == 1 {
                    RunDisposition::Completed { summary: None }
                } else {
                    RunDisposition::Failed {
                        reason: "test command failed".into(),
                        error: None,
                    }
                },
            )
            .await;
            f.release(&binding).await;
        }
    }
}
