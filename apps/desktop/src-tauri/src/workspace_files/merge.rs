//! Rebuild every candidate from authenticated patch artifacts and the current commit.
mod checkpoint;
mod runner;
mod scratch;
mod selection;
#[cfg(test)]
mod tests;

use super::{git, in_repository, tree, WRITES};
use crate::agents::{agents_patch, AgentState};
use anyhow::{ensure, Context, Result};
use codypendent_protocol::{AgentId, ArtifactId};
use scratch::Scratch;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
};
use tauri::{Runtime, State, Webview};

#[derive(Deserialize)]
struct Source {
    id: AgentId,
    artifact: ArtifactId,
}

#[derive(Deserialize)]
#[serde(tag = "choice", rename_all = "snake_case")]
enum Side {
    Ours,
    Theirs,
    Manual { text: String },
}

#[derive(Deserialize)]
struct Resolution {
    step: usize,
    path: String,
    #[serde(flatten)]
    side: Side,
}

#[derive(Serialize)]
struct Conflict {
    step: usize,
    path: String,
    text: String,
}

#[derive(Deserialize, Default)]
#[serde(tag = "action", rename_all = "snake_case")]
enum Action {
    #[default]
    Preview,
    Checkpoint,
    History,
    Inspect {
        id: String,
        paths: Vec<String>,
    },
    Rollback {
        id: String,
        paths: Vec<String>,
        expected: String,
        confirmed: bool,
    },
    Compare {
        expected: String,
        suite: runner::Suite,
    },
    Undo {
        expected: String,
        confirmed: bool,
    },
    Test {
        expected: String,
        suite: runner::Suite,
    },
    Apply {
        expected: String,
        confirmed: bool,
    },
}

#[derive(Deserialize)]
pub(crate) struct Request {
    sources: Vec<Source>,
    #[serde(default)]
    resolutions: Vec<Resolution>,
    selection: Option<selection::Selection>,
    #[serde(flatten)]
    action: Action,
}

#[derive(Serialize, Default)]
pub(crate) struct Review {
    conflicts: Vec<Conflict>,
    files: Vec<selection::File>,
    base: String,
    patch: String,
    version: String,
    baseline: Option<runner::Report>,
    report: Option<runner::Report>,
    history: Vec<checkpoint::Entry>,
    applied: bool,
}

static PASSED: LazyLock<Mutex<HashMap<PathBuf, String>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static REVIEW: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn verified(root: &Path, version: &str) -> bool {
    PASSED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(root)
        .is_some_and(|v| v == version)
}

fn receipt(root: &Path, version: Option<String>) {
    let mut records = PASSED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(version) = version {
        if records.len() >= 128 {
            records.clear();
        }
        records.insert(root.to_path_buf(), version);
    } else {
        records.remove(root);
    }
}

fn version(root: &Path, head: &str, patch: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(root.as_os_str().as_encoded_bytes());
    hasher.update(head.as_bytes());
    hasher.update(patch.as_bytes());
    hex::encode(hasher.finalize())
}

async fn prepare(
    scratch: &Scratch,
    patches: &[String],
    choices: &[Resolution],
    root: &Path,
    selection: Option<selection::Selection>,
) -> Result<Review> {
    ensure!(
        (1..=4).contains(&patches.len()),
        "Choose one to four patches."
    );
    ensure!(choices.len() <= 96, "Limit resolutions to 96 files.");
    for (step, incoming) in patches.iter().enumerate() {
        let conflicts = scratch.combine(incoming, step, choices).await?;
        if !conflicts.is_empty() {
            return Ok(Review {
                conflicts,
                ..Review::default()
            });
        }
    }
    let patch = scratch.patch().await?;
    ensure!(
        !patch.is_empty(),
        "No changes remain after combining these patches."
    );
    let (patch, files, base) = selection::filter(scratch, root, patch, selection).await?;
    Ok(Review {
        version: version(root, &scratch.head, &patch),
        files,
        base,
        patch,
        ..Review::default()
    })
}

async fn apply(
    root: &Path,
    scratch: &Scratch,
    review: &Review,
    confirmed: bool,
    checkpoint: &Path,
) -> Result<()> {
    ensure!(
        confirmed && verified(root, &review.version),
        "Run a passing test on this exact patch and confirm before applying."
    );
    let _guard = WRITES.lock().await;
    ensure!(
        scratch::head(root).await? == scratch.head,
        "HEAD changed. Preview the patches again."
    );
    ensure!(
        git::changes(root).await?.is_empty(),
        "Save or stash local changes before applying the tested patch."
    );
    tree::apply_patch(root, &review.patch, false, false, true).await?;
    let pending = checkpoint::prepare(checkpoint, root, scratch, review).await?;
    ensure!(
        scratch::head(root).await? == scratch.head && git::changes(root).await?.is_empty(),
        "Checkout changed during preparation. Preview the agent patch again."
    );
    let complete = pending.begin(checkpoint)?;
    tree::apply_patch(root, &review.patch, false, false, false).await?;
    receipt(root, None);
    complete.persist(checkpoint).context(
        "Patch applied, but its checkpoint could not be finalised. Check your working tree.",
    )?;
    Ok(())
}

async fn perform(
    root: &Path,
    patches: Vec<String>,
    choices: Vec<Resolution>,
    action: Action,
    selection: Option<selection::Selection>,
    checkpoint: &Path,
) -> Result<Review> {
    match &action {
        Action::History => return checkpoint::history(root, checkpoint).await,
        Action::Inspect { id, paths } => {
            return checkpoint::select(root, checkpoint, Some((id, paths)), None).await
        }
        Action::Rollback {
            id,
            paths,
            expected,
            confirmed,
        } => {
            return checkpoint::select(
                root,
                checkpoint,
                Some((id, paths)),
                Some((expected, *confirmed)),
            )
            .await
        }
        Action::Checkpoint => return checkpoint::review(root, checkpoint, None).await,
        Action::Undo {
            expected,
            confirmed,
        } => return checkpoint::review(root, checkpoint, Some((expected, *confirmed))).await,
        _ => {}
    }
    let scratch = Scratch::new(root).await?;
    let mut review = prepare(&scratch, &patches, &choices, root, selection).await?;
    let expected = match &action {
        Action::Compare { expected, .. }
        | Action::Test { expected, .. }
        | Action::Apply { expected, .. } => expected,
        _ => return Ok(review),
    };
    ensure!(
        !expected.is_empty() && *expected == review.version,
        "The merge changed. Preview the patches again."
    );
    let compare = matches!(&action, Action::Compare { .. });
    match action {
        Action::Compare { suite, .. } | Action::Test { suite, .. } => {
            receipt(root, None);
            if compare {
                let clean = Scratch::new(root).await?;
                ensure!(
                    clean.head == scratch.head,
                    "HEAD changed. Preview again before comparing."
                );
                let before = clean.export().await?;
                review.baseline = Some(
                    runner::run(before.path(), suite.clone())
                        .await
                        .context("Could not run the baseline suite")?,
                );
            }
            let files = scratch.export().await?;
            let result = runner::run(files.path(), suite).await?;
            if result.passed {
                ensure!(
                    scratch::head(root).await? == scratch.head,
                    "HEAD changed during verification. Preview and rerun."
                );
                receipt(root, Some(review.version.clone()));
            }
            review.report = Some(result);
        }
        Action::Apply { confirmed, .. } => {
            apply(root, &scratch, &review, confirmed, checkpoint).await?;
            review.applied = true;
        }
        _ => {}
    }
    Ok(review)
}

#[tauri::command]
pub(crate) async fn workspace_merge<R: Runtime>(
    webview: Webview<R>,
    state: State<'_, AgentState>,
    page_key: String,
    repository: String,
    request: Request,
) -> Result<Review, String> {
    crate::terminal::authorize(&webview, &page_key)?;
    let _review = REVIEW
        .try_lock()
        .map_err(|_| "Another merge is in progress.")?;
    let restoring = matches!(
        &request.action,
        Action::Checkpoint
            | Action::Undo { .. }
            | Action::History
            | Action::Inspect { .. }
            | Action::Rollback { .. }
    );
    if restoring
        && (!request.sources.is_empty()
            || !request.resolutions.is_empty()
            || request.selection.is_some())
    {
        return Err("Choose undo or agent patches separately.".into());
    }
    if !restoring && !(1..=4).contains(&request.sources.len()) {
        return Err("Choose one to four agents.".into());
    }
    let mut patches = Vec::new();
    for source in request.sources {
        let patch = agents_patch(
            webview.clone(),
            state.clone(),
            page_key.clone(),
            repository.clone(),
            source.id,
            source.artifact,
        )
        .await?;
        patches.push(patch);
    }
    let root = in_repository(repository, |root| Ok(root.to_path_buf())).await?;
    crate::terminal::authorize(&webview, &page_key)?;
    let checkpoint = checkpoint::location(&root).map_err(|e| e.to_string())?;
    perform(
        &root,
        patches,
        request.resolutions,
        request.action,
        request.selection,
        &checkpoint,
    )
    .await
    .map_err(|e| format!("{e:#}"))
}
