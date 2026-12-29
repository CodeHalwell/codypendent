//! `git.diff` and `git.apply_patch` — structured Git invocation over the granted
//! worktree. `apply_patch` runs `git apply --check` first and refuses on
//! failure; nothing is ever passed to a shell as an unparsed string.
//!
//! These are trusted, daemon-issued invocations of `git` against the run's own
//! worktree (not model-proposed programs), so — unlike [`shell.run`](super::Shell)
//! — they run with the daemon's environment. The capability check they still
//! enforce is the one the tool table names: the worktree `cwd` must be inside
//! the granted path scope and `git` must be in the command allow-list.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use codypendent_daemon::artifacts::Provenance;
use codypendent_daemon::policy::{CommandScope, PathScope, ScopeVerdict};
use codypendent_protocol::{ArtifactRef, ProposedAction, RunId};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

use super::{ArtifactSink, CapabilityKind, ToolError, IN_MEMORY_CAP};

#[path = "git_inherited_tests.rs"]
mod inherited_tests;
#[path = "git_review.rs"]
mod review;

/// The program both Git tools require in the allow-list.
const GIT: &str = "git";

/// Wall-clock bound on one git invocation. These are local worktree operations
/// (`diff`, `apply`) that finish in seconds; without a bound a wedged git (lock
/// contention, a filter/smudge process gone wrong) blocks the run forever —
/// cancellation is blind while a tool executes. Both commands set
/// `kill_on_drop`, so expiring the timeout (dropping the wait future) kills the
/// child.
const GIT_TIMEOUT_SECS: u64 = 300;
/// Hard ceiling retained for a Git diff. The prior `Command::output` path read
/// arbitrary output into daemon memory before applying the display cap.
const MAX_GIT_DIFF_BYTES: usize = 64 * 1024 * 1024;
const MAX_GIT_STDERR_BYTES: usize = 1024 * 1024;

/// Await a git wait-future under [`GIT_TIMEOUT_SECS`], surfacing expiry as a
/// structured [`ToolError::TimedOut`] for `tool`.
async fn bounded_git<T>(
    tool: &'static str,
    wait: impl std::future::Future<Output = std::io::Result<T>>,
) -> Result<T, ToolError> {
    match tokio::time::timeout(Duration::from_secs(GIT_TIMEOUT_SECS), wait).await {
        Ok(result) => result.map_err(ToolError::Io),
        Err(_elapsed) => Err(ToolError::TimedOut {
            tool,
            seconds: GIT_TIMEOUT_SECS,
        }),
    }
}

/// Guard shared by both Git tools: `git` allow-listed and `cwd` in scope.
///
/// Returns the **resolved** cwd (the no-TOCTOU seam): callers pass exactly this
/// path to `git -C`/`current_dir`, never a re-derived one, so a symlinked or
/// `..`-laden request cannot name one directory for the check and another for
/// the spawn.
fn guard(
    cwd: &std::path::Path,
    path_scope: &PathScope,
    command_scope: &CommandScope,
) -> Result<std::path::PathBuf, ToolError> {
    if !command_scope.allows_program(GIT) {
        return Err(ToolError::ProgramNotAllowed(GIT.to_string()));
    }
    let (resolved, verdict) = path_scope.resolve(cwd);
    match verdict {
        ScopeVerdict::Allowed => Ok(resolved),
        ScopeVerdict::Denied => Err(ToolError::PathDenied(cwd.to_path_buf())),
        ScopeVerdict::OutsideRoots => Err(ToolError::CwdOutOfScope(cwd.to_path_buf())),
    }
}

/// Typed input for [`GitDiff::execute`].
#[derive(Debug, Clone)]
pub struct GitDiffInput {
    /// The worktree to diff.
    pub cwd: PathBuf,
}

/// The result of `git.diff`.
#[derive(Debug, Clone)]
pub struct GitDiffOutcome {
    /// Whether the worktree has no unstaged changes.
    pub is_empty: bool,
    /// The diff text (truncated to the in-memory cap; see `truncated`).
    pub diff: String,
    /// Whether `diff` was truncated relative to the full spilled artifact.
    pub truncated: bool,
    /// The full diff spilled to the store, if non-empty.
    pub artifact: Option<ArtifactRef>,
}

/// The `git.diff` tool (worktree diff).
pub struct GitDiff;

impl GitDiff {
    /// The stable tool name.
    pub const NAME: &'static str = "git.diff";

    /// Capability classes this tool draws on (per the STEP 1.7 tool table).
    pub fn required_capabilities() -> &'static [CapabilityKind] {
        &[CapabilityKind::FileWrite, CapabilityKind::CommandExecute]
    }

    /// The [`ProposedAction`] the middleware evaluates before granting. It mirrors
    /// the actual invocation `git -C <cwd> --no-pager diff` so policy, approval,
    /// and audit see the real command (the `cwd` is `-C <dir>`, not a pathspec).
    pub fn proposed_action(input: &GitDiffInput) -> ProposedAction {
        ProposedAction::ExecuteCommand {
            program: GIT.to_string(),
            args: vec![
                "-C".to_string(),
                input.cwd.to_string_lossy().into_owned(),
                "--no-pager".to_string(),
                "diff".to_string(),
            ],
            // git is a trusted daemon-issued invocation with no model-supplied
            // bindings (its interposition vars are stripped at spawn time).
            environment: Vec::new(),
            cwd: Some(input.cwd.to_string_lossy().into_owned()),
        }
    }

    /// Produce the worktree diff, spilling the full text to `sink`.
    pub async fn execute(
        input: &GitDiffInput,
        path_scope: &PathScope,
        command_scope: &CommandScope,
        sink: &dyn ArtifactSink,
        run_id: RunId,
    ) -> Result<GitDiffOutcome, ToolError> {
        Self::execute_scoped(input, path_scope, path_scope, command_scope, sink, run_id).await
    }

    /// Run with a separate working-directory grant and filesystem read policy.
    pub async fn execute_scoped(
        input: &GitDiffInput,
        worktree_scope: &PathScope,
        read_scope: &PathScope,
        command_scope: &CommandScope,
        sink: &dyn ArtifactSink,
        run_id: RunId,
    ) -> Result<GitDiffOutcome, ToolError> {
        let cwd = guard(&input.cwd, worktree_scope, command_scope)?;
        let stdout = tracked_diff(&cwd, read_scope).await?;
        Self::store_diff(stdout, sink, run_id).await
    }

    /// Return the tree named by a lease commit, after checking that the
    /// caller may inspect the complete checkout used for verification.
    pub async fn workflow_base_tree(
        input: &GitDiffInput,
        worktree_scope: &PathScope,
        read_scope: &PathScope,
        command_scope: &CommandScope,
        base: &str,
    ) -> Result<String, ToolError> {
        let root = critique_root(input, worktree_scope, read_scope, command_scope).await?;
        let base = critique_object_id(base.as_bytes().to_vec())?;
        let mut rev = git_in_worktree(&root);
        rev.args(["rev-parse", "--verify", &format!("{base}^{{tree}}")]);
        critique_object_id(capture_git(rev, 128, &[0]).await?)
    }

    /// Capture all changes since the lease was created, independent of staging
    /// and any commits made on the worker branch. Replay the exact artifact
    /// against a second private index before the worker is released.
    pub async fn capture_workflow(
        input: &GitDiffInput,
        worktree_scope: &PathScope,
        read_scope: &PathScope,
        command_scope: &CommandScope,
        sink: &dyn ArtifactSink,
        run_id: RunId,
        base: &str,
    ) -> Result<(GitDiffOutcome, String), ToolError> {
        let root = critique_root(input, worktree_scope, read_scope, command_scope).await?;
        // A restricted write scope cannot authorize a whole-tree export.
        authorised_diff_root(&root, worktree_scope).await?;
        let base = critique_object_id(base.as_bytes().to_vec())?;
        let temp = tempfile::tempdir()?;
        let index = temp.path().join("launch");
        let mut seed = git_in_worktree(&root);
        seed.args(["read-tree", &base]);
        capture_git_with_index(seed, &index, 4096).await?;
        reject_critique_filters(&root, &index).await?;
        let mut add = git_in_worktree(&root);
        add.args([
            "-c",
            &format!("core.hooksPath={}", temp.path().display()),
            "add",
            "-A",
            "--",
            ".",
        ]);
        capture_git_with_index(add, &index, 4096).await?;
        let mut write = git_in_worktree(&root);
        write.arg("write-tree");
        let tree = critique_object_id(capture_git_with_index(write, &index, 128).await?)?;
        let actual = codypendent_daemon::worktrees::working_review_tree(&root)
            .await
            .map_err(|error| ToolError::Other(error.into()))?;
        if tree != actual {
            return Err(ToolError::Other(anyhow::anyhow!(
                "The worker's final tree cannot be represented safely from the launch tree"
            )));
        }
        let bytes = Self::critique_patch(
            input,
            worktree_scope,
            read_scope,
            command_scope,
            (&base, &tree),
            MAX_GIT_DIFF_BYTES,
        )
        .await?;
        if !bytes.is_empty() {
            // The downstream apply tool accepts UTF-8 patch text. Keep the
            // worker checkout if a non-text edit lacks a Git binary encoding.
            std::str::from_utf8(&bytes).map_err(|error| ToolError::Other(error.into()))?;
            let replay = temp.path().join("replay");
            let mut seed = git_in_worktree(&root);
            seed.args(["read-tree", &base]);
            capture_git_with_index(seed, &replay, 4096).await?;
            let mut apply = git_in_worktree(&root);
            apply.args(["apply", "--cached", "--binary", "--whitespace=nowarn", "-"]);
            capture_git_inner(apply, 4096, &[0], Some(&replay), Some(bytes.clone())).await?;
            let mut write = git_in_worktree(&root);
            write.arg("write-tree");
            let restored = critique_object_id(capture_git_with_index(write, &replay, 128).await?)?;
            if restored != tree {
                return Err(ToolError::Other(anyhow::anyhow!(
                    "The exported workflow patch does not reproduce the worker's tree"
                )));
            }
        }
        Ok((Self::store_diff(bytes, sink, run_id).await?, tree))
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn review(
        input: &GitDiffInput,
        write_scope: &PathScope,
        read_scope: &PathScope,
        command_scope: &CommandScope,
        sink: &dyn ArtifactSink,
        run_id: RunId,
        touched: &[PathBuf],
        base: Option<&str>,
    ) -> Result<(GitDiffOutcome, Vec<String>, Vec<String>), ToolError> {
        let cwd = guard(&input.cwd, write_scope, command_scope)?;
        let mut omissions = Vec::new();
        // The real index records staging choices, not the files present
        // at launch. Review against a separate index seeded with that tree.
        let mut touched = touched.to_vec();
        let temporary = base.map(|_| tempfile::tempdir()).transpose()?;
        let index = temporary.as_ref().map(|dir| dir.path().join("index"));
        if let (Some(base), Some(index)) = (base, index.as_deref()) {
            let base = critique_object_id(base.as_bytes().to_vec())?;
            let mut seed = git_in_worktree(&cwd);
            seed.args(["read-tree", &base]);
            capture_git_with_index(seed, index, 4096).await?;
            // Include files added to the real index or committed by this run.
            // Their contents still pass through the scoped new-file reader.
            let mut added = git_in_worktree(&cwd);
            added.args([
                "diff",
                "--cached",
                "--no-ext-diff",
                "--no-textconv",
                "--no-renames",
                "--name-only",
                "-z",
                "--diff-filter=A",
                &base,
                "--",
            ]);
            let paths = capture_git(added, MAX_GIT_DIFF_BYTES, &[0]).await?;
            touched.extend(
                paths
                    .split(|b| *b == 0)
                    .filter(|p| !p.is_empty())
                    .filter_map(|p| std::str::from_utf8(p).ok())
                    .map(|p| cwd.join(p)),
            );
        }
        let tracked = match authorised_diff_root(&cwd, read_scope).await {
            Ok(root) => render_tracked_diff(&root, index.as_deref()).await,
            Err(error) => Err(error),
        };
        let mut diff = match tracked {
            Ok(diff) => diff,
            Err(error)
                if touched.is_empty() && !matches!(error, ToolError::PartialDiffReadScope) =>
            {
                return Err(error)
            }
            Err(error) => {
                omissions.push(format!("tracked changes: {error}"));
                Vec::new()
            }
        };
        let names = match review::append_untracked(
            &mut diff,
            &cwd,
            read_scope,
            &touched,
            &mut omissions,
            index.as_deref(),
        )
        .await
        {
            Ok(names) => names,
            Err(error) => {
                omissions.push(format!(
                    "could not enumerate touched untracked files: {error}"
                ));
                Vec::new()
            }
        };
        Ok((
            Self::store_diff(diff, sink, run_id).await?,
            names,
            omissions,
        ))
    }

    pub(crate) async fn critique_tree(
        input: &GitDiffInput,
        write_scope: &PathScope,
        read_scope: &PathScope,
        command_scope: &CommandScope,
    ) -> Result<(String, String), ToolError> {
        let root = critique_root(input, write_scope, read_scope, command_scope).await?;
        let mut head = git_in_worktree(&root);
        head.args(["rev-parse", "--verify", "HEAD"]);
        let base = critique_object_id(capture_git(head, 128, &[0]).await?)?;
        let temporary = tempfile::tempdir()?;
        let index = temporary.path().join("index");
        let private_git = || {
            let mut git = git_in_worktree(&root);
            git.args([
                "-c",
                &format!("core.hooksPath={}", temporary.path().display()),
            ]);
            git
        };
        let mut init = private_git();
        init.args(["read-tree", &base]);
        capture_git_with_index(init, &index, 4096).await?;
        reject_critique_filters(&root, &index).await?;
        let mut tracked = private_git();
        tracked.args(["add", "-u", "--", "."]);
        capture_git_with_index(tracked, &index, 4096).await?;
        let mut add = private_git();
        add.args([
            "add",
            "-A",
            "--",
            ".",
            ":(exclude,glob)**/*.pyc",
            ":(exclude,glob)**/*.pyo",
        ]);
        capture_git_with_index(add, &index, 4096).await?;
        let mut write = private_git();
        write.arg("write-tree");
        let tree = critique_object_id(capture_git_with_index(write, &index, 128).await?)?;
        let mut listing = git_in_worktree(&root);
        listing.args(["ls-tree", "-r", "-z", &tree]);
        if capture_git(listing, MAX_GIT_DIFF_BYTES, &[0])
            .await?
            .split(|byte| *byte == 0)
            .any(|entry| entry.starts_with(b"160000 "))
        {
            return Err(ToolError::Other(anyhow::anyhow!(
                "Critique cannot snapshot a repository with Git links"
            )));
        }
        Ok((base, tree))
    }

    pub(crate) async fn critique_patch(
        input: &GitDiffInput,
        write_scope: &PathScope,
        read_scope: &PathScope,
        command_scope: &CommandScope,
        objects: (&str, &str),
        limit: usize,
    ) -> Result<Vec<u8>, ToolError> {
        let root = critique_root(input, write_scope, read_scope, command_scope).await?;
        let mut diff = git_in_worktree(&root);
        diff.args([
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--binary",
            "--full-index",
            "--no-renames",
            objects.0,
            objects.1,
            "--",
        ]);
        capture_git(diff, limit, &[0]).await
    }

    async fn store_diff(
        stdout: Vec<u8>,
        sink: &dyn ArtifactSink,
        run_id: RunId,
    ) -> Result<GitDiffOutcome, ToolError> {
        let is_empty = stdout.is_empty();
        let artifact = if is_empty {
            None
        } else {
            let provenance = Provenance::tool_output(Self::NAME, run_id);
            Some(
                sink.store("text/x-diff", provenance, &stdout)
                    .await
                    .map_err(ToolError::Other)?,
            )
        };

        let full = String::from_utf8_lossy(&stdout);
        let truncated = full.len() > IN_MEMORY_CAP;
        let diff = if truncated {
            let mut end = IN_MEMORY_CAP;
            while end > 0 && !full.is_char_boundary(end) {
                end -= 1;
            }
            full[..end].to_string()
        } else {
            full.into_owned()
        };

        Ok(GitDiffOutcome {
            is_empty,
            diff,
            truncated,
            artifact,
        })
    }
}

async fn critique_root(
    input: &GitDiffInput,
    write_scope: &PathScope,
    read_scope: &PathScope,
    command_scope: &CommandScope,
) -> Result<PathBuf, ToolError> {
    let cwd = guard(&input.cwd, write_scope, command_scope)?;
    let root = authorised_diff_root(&cwd, read_scope).await?;
    if cwd != root {
        return Err(ToolError::PartialDiffReadScope);
    }
    Ok(root)
}

async fn reject_critique_filters(root: &Path, index: &Path) -> Result<(), ToolError> {
    let mut list = git_in_worktree(root);
    list.args([
        "ls-files",
        "--cached",
        "--others",
        "--exclude-standard",
        "-z",
    ]);
    let paths = capture_git_with_index(list, index, MAX_GIT_DIFF_BYTES).await?;
    if paths.is_empty() {
        return Ok(());
    }
    let mut check = git_in_worktree(root);
    check.args(["check-attr", "--stdin", "-z", "filter"]);
    let attributes =
        capture_git_inner(check, MAX_GIT_DIFF_BYTES, &[0], Some(index), Some(paths)).await?;
    let attributes: Vec<_> = attributes.split(|byte| *byte == 0).collect();
    if attributes
        .as_chunks::<3>()
        .0
        .iter()
        .any(|record| !matches!(record[2], b"unspecified" | b"unset" | b"set"))
    {
        return Err(ToolError::Other(anyhow::anyhow!(
            "Critique cannot snapshot a candidate that uses Git content filters"
        )));
    }
    Ok(())
}

fn critique_object_id(output: Vec<u8>) -> Result<String, ToolError> {
    let value = String::from_utf8(output).map_err(|_| {
        ToolError::Other(anyhow::anyhow!(
            "Git returned an invalid candidate identity"
        ))
    })?;
    let value = value.trim();
    if matches!(value.len(), 40 | 64) && value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Ok(value.to_owned());
    }
    Err(ToolError::Other(anyhow::anyhow!(
        "Git returned an invalid candidate identity"
    )))
}

async fn worktree_root(cwd: &Path) -> Result<PathBuf, ToolError> {
    let mut command = Command::new(GIT);
    command
        .current_dir(cwd)
        .args(["-c", "core.fsmonitor=false", "rev-parse", "--show-toplevel"]);
    let bytes = capture_git(command, 64 * 1024, &[0]).await?;
    let bytes = bytes.strip_suffix(b"\n").unwrap_or(&bytes);
    #[cfg(unix)]
    let path = Path::new(<std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(bytes));
    #[cfg(not(unix))]
    let path = Path::new(std::str::from_utf8(bytes).map_err(|_| ToolError::PartialDiffReadScope)?);
    if !path.is_absolute() {
        return Err(ToolError::PartialDiffReadScope);
    }
    Ok(tokio::fs::canonicalize(path).await?)
}

async fn tracked_diff(cwd: &Path, read_scope: &PathScope) -> Result<Vec<u8>, ToolError> {
    render_tracked_diff(&authorised_diff_root(cwd, read_scope).await?, None).await
}

async fn authorised_diff_root(cwd: &Path, read_scope: &PathScope) -> Result<PathBuf, ToolError> {
    let root = worktree_root(cwd).await?;
    let metadata = root.join(".git");
    // Rename detection examines both endpoints. Filtering a denied endpoint
    // with a pathspec would publish the other as an addition or deletion.
    if !cwd.starts_with(&root)
        || !read_scope.allows(&root)
        || read_scope
            .deny
            .iter()
            .any(|path| path.starts_with(&root) && !path.starts_with(&metadata))
    {
        return Err(ToolError::PartialDiffReadScope);
    }
    Ok(root)
}

fn git_in_worktree(root: &Path) -> Command {
    let mut command = Command::new(GIT);
    command
        .arg("-C")
        .arg(root)
        .arg("--work-tree")
        .arg(root)
        .args(["-c", "core.fsmonitor=false", "--no-pager"])
        .current_dir(root);
    command
}

async fn render_tracked_diff(root: &Path, index: Option<&Path>) -> Result<Vec<u8>, ToolError> {
    let mut command = git_in_worktree(root);
    command.args([
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        "--submodule=short",
    ]);
    if index.is_some() {
        command.arg("--binary");
    }
    capture_git_inner(command, MAX_GIT_DIFF_BYTES, &[0], index, None).await
}

async fn capture_git(
    command: Command,
    cap: usize,
    allowed_codes: &[i32],
) -> Result<Vec<u8>, ToolError> {
    capture_git_inner(command, cap, allowed_codes, None, None).await
}

async fn capture_git_with_index(
    command: Command,
    index: &Path,
    cap: usize,
) -> Result<Vec<u8>, ToolError> {
    capture_git_inner(command, cap, &[0], Some(index), None).await
}

async fn capture_git_inner(
    mut command: Command,
    cap: usize,
    allowed_codes: &[i32],
    index: Option<&Path>,
    input: Option<Vec<u8>>,
) -> Result<Vec<u8>, ToolError> {
    harden_git_env(&mut command);
    if let Some(index) = index {
        command.env("GIT_INDEX_FILE", index);
    }
    let mut child = command
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(map_spawn)?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let stdin = child.stdin.take();
    let (status, (data, overflow), (stderr, _), ()) = bounded_git(GitDiff::NAME, async {
        tokio::try_join!(
            child.wait(),
            drain_capped(stdout, cap),
            drain_capped(stderr, MAX_GIT_STDERR_BYTES),
            async move {
                if let (Some(mut stdin), Some(input)) = (stdin, input) {
                    stdin.write_all(&input).await?;
                }
                Ok(())
            },
        )
    })
    .await?;
    if !status
        .code()
        .is_some_and(|code| allowed_codes.contains(&code))
    {
        return Err(ToolError::Other(anyhow::anyhow!(
            "git diff failed: {}",
            String::from_utf8_lossy(&stderr).trim()
        )));
    }
    if overflow {
        return Err(ToolError::Other(anyhow::anyhow!(
            "git diff exceeded the {cap}-byte safety limit"
        )));
    }
    Ok(data)
}

async fn drain_capped<R: AsyncRead + Unpin>(
    reader: Option<R>,
    cap: usize,
) -> std::io::Result<(Vec<u8>, bool)> {
    let Some(mut reader) = reader else {
        return Ok((Vec::new(), false));
    };
    let mut retained = Vec::new();
    let mut chunk = vec![0u8; 8192];
    let mut overflow = false;
    loop {
        let read = reader.read(&mut chunk).await?;
        if read == 0 {
            break;
        }
        let remaining = cap.saturating_sub(retained.len());
        let take = remaining.min(read);
        retained.extend_from_slice(&chunk[..take]);
        overflow |= take < read;
    }
    Ok((retained, overflow))
}

/// Typed input for [`ApplyPatch::execute`].
#[derive(Debug, Clone)]
pub struct ApplyPatchInput {
    /// The worktree to apply into.
    pub cwd: PathBuf,
    /// The unified-diff patch text.
    pub patch: String,
}

/// The result of a successful `git.apply_patch`.
#[derive(Debug, Clone)]
pub struct ApplyPatchOutcome {
    /// Always `true` on success (the error path carries the refusal).
    pub applied: bool,
    /// In-scope destinations reported by Git for the applied patch.
    pub touched_files: Vec<PathBuf>,
}

/// The `git.apply_patch` tool.
pub struct ApplyPatch;

impl ApplyPatch {
    /// The stable tool name.
    pub const NAME: &'static str = "git.apply_patch";

    /// Capability classes this tool draws on (per the STEP 1.7 tool table).
    pub fn required_capabilities() -> &'static [CapabilityKind] {
        &[CapabilityKind::FileWrite, CapabilityKind::CommandExecute]
    }

    /// The [`ProposedAction`] the middleware evaluates before granting. It mirrors
    /// the actual invocation `git -C <cwd> apply` (the patch text arrives on
    /// stdin) so policy, approval, and audit see the real command.
    pub fn proposed_action(input: &ApplyPatchInput) -> ProposedAction {
        ProposedAction::ExecuteCommand {
            program: GIT.to_string(),
            args: vec![
                "-C".to_string(),
                input.cwd.to_string_lossy().into_owned(),
                "apply".to_string(),
            ],
            environment: Vec::new(),
            cwd: Some(input.cwd.to_string_lossy().into_owned()),
        }
    }

    /// Apply `input.patch` to the worktree. Runs `git apply --check` first and
    /// refuses (without mutating anything) if the patch does not apply cleanly.
    pub async fn execute(
        input: &ApplyPatchInput,
        path_scope: &PathScope,
        command_scope: &CommandScope,
    ) -> Result<ApplyPatchOutcome, ToolError> {
        let cwd = guard(&input.cwd, path_scope, command_scope)?;

        // Dry run first — refuse before touching the worktree.
        let check =
            run_git_apply(&cwd, &["apply", "--check", "--numstat", "-z"], &input.patch).await?;
        if !check.status.success() {
            let stderr = String::from_utf8_lossy(&check.stderr).into_owned();
            return Err(ToolError::PatchDoesNotApply(stderr.trim().to_string()));
        }

        let touched_files = review::patch_destinations(&cwd, path_scope, &check.stdout).await;
        // Real apply.
        let applied = run_git_apply(&cwd, &["apply"], &input.patch).await?;
        if !applied.status.success() {
            let stderr = String::from_utf8_lossy(&applied.stderr).into_owned();
            return Err(ToolError::PatchDoesNotApply(stderr.trim().to_string()));
        }

        Ok(ApplyPatchOutcome {
            applied: true,
            touched_files,
        })
    }
}

/// Run `git -C <cwd> <args…>` feeding `patch` on stdin, capturing output.
async fn run_git_apply(
    cwd: &std::path::Path,
    args: &[&str],
    patch: &str,
) -> Result<std::process::Output, ToolError> {
    let mut command = Command::new(GIT);
    command
        .arg("-C")
        .arg(cwd)
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    harden_git_env(&mut command);
    let mut child = command.spawn().map_err(map_spawn)?;

    {
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| ToolError::Other(anyhow::anyhow!("git stdin unavailable")))?;
        stdin.write_all(patch.as_bytes()).await?;
        stdin.shutdown().await?;
    }

    bounded_git(ApplyPatch::NAME, child.wait_with_output()).await
}

/// Strip ambient git interposition variables (a repo config or the daemon's own
/// environment could set these to run an arbitrary program during `diff`/`apply`)
/// and disable credential prompting. Unlike `shell.run`, git legitimately
/// inherits the daemon environment as a trusted, daemon-issued invocation, so
/// this removes only the known execution hooks rather than clearing wholesale.
fn harden_git_env(command: &mut Command) {
    for key in [
        "GIT_EXTERNAL_DIFF",
        "GIT_SSH_COMMAND",
        "GIT_SSH",
        "GIT_PROXY_COMMAND",
        "GIT_PAGER",
        "GIT_EDITOR",
        "GIT_ASKPASS",
        "GIT_DIR",
        "GIT_COMMON_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_PREFIX",
        "GIT_SHALLOW_FILE",
        "GIT_GRAFT_FILE",
        "GIT_REPLACE_REF_BASE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_CEILING_DIRECTORIES",
        "GIT_DISCOVERY_ACROSS_FILESYSTEM",
        "GIT_IMPLICIT_WORK_TREE",
        "GIT_NAMESPACE",
        // The whole injected-config family: the deprecated GIT_CONFIG plus the
        // modern GIT_CONFIG_GLOBAL/SYSTEM overrides and GIT_CONFIG_COUNT/
        // KEY_n/VALUE_n parameter injection — any of these can point diff/apply
        // at config that runs an arbitrary program (core.fsmonitor, filters).
        "GIT_CONFIG",
        "GIT_CONFIG_GLOBAL",
        "GIT_CONFIG_SYSTEM",
        "GIT_CONFIG_PARAMETERS",
    ] {
        command.env_remove(key);
    }
    // GIT_CONFIG_COUNT gates the numbered KEY_n/VALUE_n pairs; removing the
    // count disables the whole set without enumerating n.
    command.env_remove("GIT_CONFIG_COUNT");
    command.env("GIT_TERMINAL_PROMPT", "0");
    command.env("GIT_OPTIONAL_LOCKS", "0");
}

/// Map a spawn failure, distinguishing a missing `git` binary.
fn map_spawn(e: std::io::Error) -> ToolError {
    if e.kind() == std::io::ErrorKind::NotFound {
        ToolError::ProgramNotFound(GIT.to_string())
    } else {
        ToolError::Io(e)
    }
}

#[cfg(test)]
mod tests {
    use super::GIT_TIMEOUT_SECS;
    use crate::tools::ABSOLUTE_MAX_TIMEOUT;

    /// `git.diff` and `git.apply_patch` both run under [`GIT_TIMEOUT_SECS`] via
    /// `bounded_git` (C12: these tools previously had no timeout at all). Pin —
    /// at compile time — that the bound is a real, finite ceiling within the
    /// runtime's absolute wall-clock maximum, so neither can hang the agent loop
    /// forever.
    #[test]
    fn git_tool_timeout_is_bounded() {
        const { assert!(GIT_TIMEOUT_SECS > 0) };
        const { assert!(GIT_TIMEOUT_SECS <= ABSOLUTE_MAX_TIMEOUT.as_secs()) };
    }
}
