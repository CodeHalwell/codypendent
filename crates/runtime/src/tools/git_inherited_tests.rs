//! Only tests added by a replayable sequence of daemon review artifacts may be
//! edited as the session's own work. The repository index is never consulted.
use super::{
    capture_git, capture_git_inner, capture_git_with_index, critique_object_id, critique_root,
    git_in_worktree, Command, CommandScope, GitDiff, GitDiffInput, Path, PathBuf, PathScope,
};
use crate::build_checks::PriorBuild;
use crate::hosted_test_preservation::{is_test_source, MAX_TEST_FILE_BYTES};
use anyhow::{ensure, Result};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

fn git(root: &Path) -> Command {
    let mut cmd = git_in_worktree(root);
    cmd.args([
        "--no-replace-objects",
        "--literal-pathspecs",
        "-c",
        "core.hooksPath=/dev/null",
    ]);
    cmd
}

async fn additions(root: &Path, from: &str, to: &str) -> Result<BTreeMap<PathBuf, String>> {
    let mut diff = git(root);
    diff.args([
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        "--raw",
        "--no-abbrev",
        "-z",
        "--find-renames",
        "--diff-filter=A",
        from,
        to,
        "--",
    ]);
    let data = capture_git(diff, 1024 * 1024, &[0]).await?;
    let mut entries = data.split(|b| *b == 0);
    let mut files = BTreeMap::new();
    while let Some(record) = entries.next().filter(|record| !record.is_empty()) {
        let path = std::str::from_utf8(
            entries
                .next()
                .ok_or_else(|| anyhow::anyhow!("missing added path"))?,
        )?;
        let fields = std::str::from_utf8(record)?
            .split_whitespace()
            .collect::<Vec<_>>();
        if let [":000000", "100644" | "100755", _, blob, "A"] = fields.as_slice() {
            if is_test_source(Path::new(path)) {
                files.insert(
                    PathBuf::from(path),
                    critique_object_id(blob.as_bytes().to_vec())?,
                );
            }
        }
    }
    Ok(files)
}

impl GitDiff {
    pub(crate) async fn replayed_test_files(
        input: &GitDiffInput,
        write_scope: &PathScope,
        read_scope: &PathScope,
        command_scope: &CommandScope,
        original_head: &str,
        turns: Vec<PriorBuild>,
        launch: &str,
    ) -> Result<BTreeMap<PathBuf, [u8; 32]>> {
        let root = critique_root(input, write_scope, read_scope, command_scope).await?;
        ensure!(!turns.is_empty(), "missing Build history");
        // Resolve only complete immutable OIDs, never a mutable ref or HEAD.
        let mut resolve = git(&root);
        resolve.arg("rev-parse");
        for id in turns
            .iter()
            .flat_map(|turn| [&turn.launch, &turn.terminal])
            .map(String::as_str)
            .chain([launch, original_head])
        {
            let oid = critique_object_id(id.as_bytes().to_vec())?;
            resolve.arg(format!("{oid}^{{tree}}"));
        }
        let trees = String::from_utf8(capture_git(resolve, 64 * 1024, &[0]).await?)?;
        let trees: Vec<_> = trees.lines().collect();
        ensure!(
            trees.len() == 2 * turns.len() + 2,
            "missing Build checkpoint"
        );
        let (first, last, head) = (trees[0], trees[trees.len() - 2], trees[trees.len() - 1]);
        let mut created = additions(&root, first, last).await?;
        // A file deleted by a user's working-copy baseline is still a project test.
        if head != first {
            let new_to_project = additions(&root, head, last).await?;
            created.retain(|name, _| new_to_project.contains_key(name));
        }
        if created.is_empty() {
            return Ok(BTreeMap::new());
        }
        let scratch = tempfile::tempdir()?;
        let index = scratch.path().join("review");
        let mut seed = git(&root);
        seed.args(["read-tree", first]);
        capture_git_with_index(seed, &index, 4096).await?;
        for (turn, chain) in turns.into_iter().zip(trees.windows(3).step_by(2)) {
            ensure!(chain[1] == chain[2], "Build handoff has diverged");
            if turn.patch.is_empty() {
                ensure!(chain[0] == chain[1], "unattributed Build changes");
                continue;
            }
            let mut apply = git(&root);
            apply.args(["apply", "--cached", "--binary", "--whitespace=nowarn", "-"]);
            capture_git_inner(apply, 4096, &[0], Some(&index), Some(turn.patch)).await?;
            let mut write = git(&root);
            write.arg("write-tree");
            let replayed = critique_object_id(capture_git_with_index(write, &index, 128).await?)?;
            ensure!(
                replayed == chain[1],
                "review artifact does not reproduce the saved turn"
            );
        }
        let mut digests = BTreeMap::new();
        for (path, blob) in created.into_iter().take(64) {
            let mut read = git(&root);
            read.args(["cat-file", "blob", &blob]);
            let bytes = capture_git(read, MAX_TEST_FILE_BYTES, &[0]).await?;
            digests.insert(path, Sha256::digest(&bytes).into());
        }
        Ok(digests)
    }
}
