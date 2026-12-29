//! Pin the observable checkout and the proposed content before parking.
//! The approval records a digest of this entire object, including the target.
use super::*;
use anyhow::{ensure, Context};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Publication {
    pub(super) plan: PublishPlan,
    pub(super) repository: PathBuf,
    repository_id: codypendent_protocol::RepositoryId,
    head: String,
    reference: Option<String>,
    destination_tip: Option<String>,
    preimage: String,
    push_remote_digest: Option<String>,
}

pub(super) async fn checkout(
    pool: &SqlitePool,
    session: Option<SessionId>,
    requested: Option<String>,
) -> anyhow::Result<PathBuf> {
    let mut roots = vec![requested];
    if let Some(session) = session {
        let stored: Option<String> = sqlx::query_scalar(
            "SELECT repository FROM sessions WHERE id = ? AND state != 'closed'",
        )
        .bind(session.to_string())
        .fetch_one(pool)
        .await?;
        roots.push(stored);
        roots.push(
            codypendent_daemon::commands::session_run_provenance(pool, session)
                .await?
                .repository,
        );
    }
    let mut bound = None;
    for raw in roots.into_iter().flatten() {
        ensure!(
            Path::new(&raw).is_absolute(),
            "Publication needs an absolute checkout path"
        );
        let canonical = crate::scan::discover_repository_root(Path::new(&raw))
            .context("Publication requires an existing Git checkout")?;
        ensure!(
            bound.as_ref().is_none_or(|old| old == &canonical),
            "Publication checkout conflicts with attached session"
        );
        bound = Some(canonical);
    }
    bound.context("Select a repository and request publication again")
}

fn digest(bytes: impl AsRef<[u8]>) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub(super) async fn inspect_path(root: &Path, path: &str) -> anyhow::Result<()> {
    let mut cursor = root.to_owned();
    for part in Path::new(path).components() {
        ensure!(
            matches!(part, std::path::Component::Normal(_))
                && !part.as_os_str().eq_ignore_ascii_case(".git"),
            "Invalid publication path"
        );
        cursor.push(part);
        match tokio::fs::symlink_metadata(&cursor).await {
            Ok(metadata) => ensure!(
                !metadata.is_symlink() && (metadata.is_file() || metadata.is_dir()),
                "Invalid publication path component"
            ),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

impl Publication {
    pub(super) async fn bind(repository: PathBuf, plan: PublishPlan) -> anyhow::Result<Self> {
        ensure!(
            crate::scan::discover_repository_root(&repository).as_ref() == Some(&repository),
            "Publication checkout moved"
        );
        let repository_id = codypendent_knowledge::stable_repository_id(&repository);
        let head = run_git(&repository, &["rev-parse", "--verify", "HEAD"])
            .await?
            .trim()
            .to_owned();
        let reference = current_branch(&repository).await;
        let target = &plan.target;
        let path = target.path();
        inspect_path(&repository, path).await?;
        let (destination_tip, preimage) = match target {
            KnowledgeTarget::RepositoryFile { .. } => {
                let content = match tokio::fs::read(repository.join(path)).await {
                    Ok(bytes) => digest(bytes),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        "absent".to_owned()
                    }
                    Err(error) => return Err(error.into()),
                };
                let staged = run_git(&repository, &["ls-files", "--stage", "--", path]).await?;
                (None, digest(format!("{staged}\n{content}")))
            }
            KnowledgeTarget::DocsBranchCommit { branch, .. }
            | KnowledgeTarget::DocumentationPr { branch, .. } => {
                let name = format!("refs/heads/{branch}");
                run_git(&repository, &["check-ref-format", &name]).await?;
                let refs = run_git(
                    &repository,
                    &["for-each-ref", "--format=%(refname) %(objectname)", &name],
                )
                .await?;
                let tip = refs
                    .lines()
                    .find_map(|line| line.strip_prefix(&format!("{name} ")))
                    .map(str::to_owned);
                let base = tip.as_deref().unwrap_or(&head);
                let previous = run_git(&repository, &["ls-tree", base, "--", path]).await?;
                (tip, digest(previous))
            }
        };
        let push_remote_digest = if matches!(target, KnowledgeTarget::DocumentationPr { .. }) {
            let push = run_git(
                &repository,
                &["remote", "get-url", "--push", "--all", "origin"],
            )
            .await?;
            let fetch = run_git(&repository, &["remote", "get-url", "origin"]).await?;
            Some(digest(format!("{push}\n{fetch}")))
        } else {
            None
        };
        ensure!(
            digest(&plan.rendered) == plan.rendered_hash,
            "Rendered publication digest mismatch"
        );
        Ok(Self {
            plan,
            repository,
            repository_id,
            head,
            reference,
            destination_tip,
            preimage,
            push_remote_digest,
        })
    }

    pub(super) fn description(&self) -> anyhow::Result<String> {
        Ok(format!(
            "{} in {} at {} ({}) • content {} • plan {}",
            describe_target(&self.plan.target),
            self.repository.display(),
            self.reference.as_deref().unwrap_or("detached HEAD"),
            self.head,
            self.plan.rendered_hash,
            digest(serde_json::to_vec(self)?)
        ))
    }

    pub(super) async fn validate(
        &self,
        pool: &SqlitePool,
        approval: ApprovalId,
        run: RunId,
        document: DocumentId,
    ) -> anyhow::Result<()> {
        let (action, session): (String, String) = sqlx::query_as(
            "SELECT a.action_json,r.session_id FROM approvals a JOIN runs r ON r.id=a.run_id
             WHERE a.id=? AND a.run_id=? AND a.state='approved' AND r.state='WaitingForApproval'",
        )
        .bind(approval.to_string())
        .bind(run.to_string())
        .fetch_one(pool)
        .await?;
        let expected = ProposedAction::PublishDocument {
            document_id: document,
            target: self.description()?,
            changed_files: self.plan.changed_files.clone(),
            git_action: self.plan.git_action.clone(),
        };
        ensure!(
            serde_json::from_str::<ProposedAction>(&action)? == expected,
            "Approved publication does not match the stored plan"
        );
        checkout(
            pool,
            Some(session.parse()?),
            Some(self.repository.to_string_lossy().into_owned()),
        )
        .await?;
        let doc = DocumentStore::new()
            .snapshot_document(pool, document)
            .await?
            .context("Missing publication document")?;
        ensure!(
            plan_publication(&doc, self.plan.target.clone()) == self.plan,
            "Document changed after approval was requested"
        );
        ensure!(
            Self::bind(self.repository.clone(), self.plan.clone()).await? == *self,
            "Publication destination changed, request approval again"
        );
        Ok(())
    }
}
