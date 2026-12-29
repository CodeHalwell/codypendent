//! Capture touched untracked files for a native run's review. The writer supplies the paths,
//! Git filters out tracked and ignored entries, and the scoped reader supplies
//! the bytes. Git formats the patch from private copies without touching the index.

use std::collections::BTreeSet;
use std::io::{self, Read};

use super::{capture_git, Command, Path, PathBuf, PathScope, ToolError, GIT, MAX_GIT_DIFF_BYTES};
use crate::tools::secure_fs;

/// Git's own patch parser emits NUL-terminated numstat rows relative to the
/// repository root, including when invoked in a subdirectory.
pub(super) async fn patch_destinations(
    cwd: &Path,
    scope: &PathScope,
    numstat: &[u8],
) -> Vec<PathBuf> {
    if numstat.is_empty() {
        return Vec::new();
    }
    let Ok(root) = super::worktree_root(cwd).await else {
        return Vec::new();
    };
    let mut touched = Vec::new();
    for row in numstat.split(|byte| *byte == 0) {
        let Some(name) = row
            .splitn(3, |byte| *byte == b'\t')
            .nth(2)
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
        else {
            continue;
        };
        let relative = Path::new(name);
        if relative
            .components()
            .any(|part| !matches!(part, std::path::Component::Normal(_)))
        {
            continue;
        }
        let path = root.join(relative);
        if !name.is_empty() && scope.allows(&path) {
            touched.push(path);
        }
    }
    touched
}

pub(super) async fn append_untracked(
    patch: &mut Vec<u8>,
    cwd: &Path,
    read_scope: &PathScope,
    touched: &[PathBuf],
    omissions: &mut Vec<String>,
    index: Option<&Path>,
) -> Result<Vec<String>, ToolError> {
    let candidates: BTreeSet<&str> = touched
        .iter()
        .filter_map(|path| {
            let relative = path.strip_prefix(cwd).ok()?;
            if relative
                .components()
                .any(|part| !matches!(part, std::path::Component::Normal(_)))
            {
                return None;
            }
            relative.to_str().filter(|name| !name.is_empty())
        })
        .collect();
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    let mut names = Vec::new();
    for chunk in candidates.iter().collect::<Vec<_>>().chunks(32) {
        let mut command = Command::new(GIT);
        command
            .current_dir(cwd)
            .args([
                "-c",
                "core.fsmonitor=false",
                "--literal-pathspecs",
                "ls-files",
                "--others",
                "--exclude-standard",
                "-z",
                "--",
            ])
            .args(chunk);
        let paths =
            super::capture_git_inner(command, MAX_GIT_DIFF_BYTES, &[0], index, None).await?;
        for path in paths.split(|byte| *byte == 0) {
            // A former file might now be a directory. Its descendants were never
            // attributed to this writer, even when Git accepts its directory pathspec.
            if let Ok(name) = std::str::from_utf8(path) {
                if candidates.contains(name) {
                    names.push(name.to_owned());
                }
            }
        }
    }
    names.sort_unstable();
    names.dedup();
    let mut captured = Vec::new();
    for name in names {
        let budget = MAX_GIT_DIFF_BYTES - patch.len();
        let result = diff_new_file(cwd, read_scope, &name, budget).await;
        match result {
            Ok(bytes) => {
                patch.extend(bytes);
                captured.push(name);
            }
            Err(
                error @ (ToolError::PathDenied(_)
                | ToolError::PathOutOfScope(_)
                | ToolError::NotRegularFile(_)),
            ) => omissions.push(format!("{name}: {}", error.code())),
            Err(error) => omissions.push(format!("{name}: {error}")),
        }
    }
    Ok(captured)
}

async fn diff_new_file(
    root: &Path,
    scope: &PathScope,
    name: &str,
    budget: usize,
) -> Result<Vec<u8>, ToolError> {
    let source = root.join(name);
    let scope = scope.clone();
    let relative = name.to_owned();
    let snapshot = tokio::task::spawn_blocking(move || {
        let scoped = secure_fs::open_read(&source, &scope)?;
        let metadata = scoped.file.metadata()?;
        if scoped.path != source {
            return Err(ToolError::NotRegularFile(source));
        }
        #[cfg(unix)]
        if std::os::unix::fs::MetadataExt::nlink(&metadata) != 1 {
            return Err(ToolError::Other(anyhow::anyhow!(
                "file has multiple hard links"
            )));
        }
        let too_large =
            || ToolError::Other(anyhow::anyhow!("file exceeds remaining changeset budget"));
        if metadata.len() > budget as u64 {
            return Err(too_large());
        }
        let snapshot = tempfile::tempdir()?;
        let destination = snapshot.path().join("b").join(relative);
        std::fs::create_dir_all(destination.parent().expect("relative entry under snapshot"))?;
        let mut file = std::fs::File::create_new(destination)?;
        if io::copy(&mut scoped.file.take(budget as u64 + 1), &mut file)? > budget as u64 {
            return Err(too_large());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if metadata.permissions().mode() & 0o100 != 0 {
                file.set_permissions(std::fs::Permissions::from_mode(0o700))?;
            }
        }
        Ok(snapshot)
    })
    .await
    .map_err(|e| ToolError::Other(anyhow::anyhow!("changeset reader failed: {e}")))??;
    let mut command = Command::new(GIT);
    command.current_dir(snapshot.path()).args([
        "-c",
        "core.quotePath=false",
        "diff",
        "--no-index",
        "--no-prefix",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        "--binary",
        "--",
        "/dev/null",
    ]);
    command.arg(Path::new("b").join(name));
    capture_git(command, budget, &[1]).await
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::{symlink, PermissionsExt};

    fn git_in(root: &Path, args: &[&str]) {
        let out = std::process::Command::new(GIT)
            .current_dir(root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[tokio::test]
    async fn workflow_patch_round_trips_committed_staged_unstaged_new_and_binary_files() {
        use super::super::{CommandScope, GitDiff, GitDiffInput};
        use crate::tools::ClosureSink;
        use codypendent_protocol::{ArtifactId, ArtifactRef, DataClassification, RunId};
        use sha2::{Digest, Sha256};
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        git_in(&root, &["init", "-q"]);
        git_in(&root, &["config", "user.email", "test@example.invalid"]);
        git_in(&root, &["config", "user.name", "test"]);
        for name in ["committed", "staged", "unstaged"] {
            fs::write(root.join(name), "before\n").unwrap();
        }
        git_in(&root, &["add", "."]);
        git_in(&root, &["commit", "-qm", "base"]);
        let launch = std::process::Command::new(GIT)
            .current_dir(&root)
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap();
        let base = String::from_utf8(launch.stdout).unwrap();
        fs::write(root.join("committed"), "first\n").unwrap();
        git_in(&root, &["commit", "-qam", "agent commit"]);
        fs::write(root.join("staged"), "second\n").unwrap();
        git_in(&root, &["add", "staged"]);
        fs::write(root.join("unstaged"), "third\n").unwrap();
        fs::write(root.join("new"), "fourth\n").unwrap();
        fs::write(root.join("binary"), [0, 255, 0, 1]).unwrap();
        let index = root.join(".git/index");
        let before = fs::read(&index).unwrap();
        let full = PathScope::new(vec![root.clone()], vec![root.join(".git")]);
        let commands = CommandScope {
            allowed_programs: vec!["git".into()],
            maximum_seconds: 0,
        };
        let sink = ClosureSink(|media_type: String, _, bytes: Vec<u8>| async move {
            Ok(ArtifactRef {
                id: ArtifactId::new(),
                media_type,
                byte_length: bytes.len() as u64,
                sha256: hex::encode(Sha256::digest(&bytes)),
                sensitivity: DataClassification::Internal,
            })
        });
        let (outcome, tree) = GitDiff::capture_workflow(
            &GitDiffInput { cwd: root.clone() },
            &full,
            &full,
            &commands,
            &sink,
            RunId::new(),
            base.trim(),
        )
        .await
        .unwrap();
        for expected in ["+first", "+second", "+third", "+fourth", "GIT binary patch"] {
            assert!(outcome.diff.contains(expected), "missing {expected}");
        }
        assert_eq!(fs::read(index).unwrap(), before);
        assert_eq!(
            codypendent_daemon::worktrees::working_review_tree(&root)
                .await
                .unwrap(),
            tree
        );
    }

    #[tokio::test]
    async fn tracked_review_requires_coverage_of_the_real_git_root() {
        use super::super::{CommandScope, GitDiff, GitDiffInput};
        use crate::tools::ClosureSink;
        use codypendent_protocol::{ArtifactId, ArtifactRef, DataClassification, RunId};
        use sha2::{Digest, Sha256};

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        git_in(&root, &["init", "-q"]);
        fs::create_dir(root.join("src")).unwrap();
        fs::write(root.join("tracked"), "before\n").unwrap();
        git_in(&root, &["add", "--", "tracked"]);
        fs::write(root.join("tracked"), "tracked change\n").unwrap();
        fs::write(root.join("src/new"), "created content\n").unwrap();
        fs::write(root.join(".gitattributes"), "tracked diff=custom\n").unwrap();
        git_in(&root, &["config", "diff.external", "missing-external-diff"]);
        git_in(
            &root,
            &["config", "diff.custom.textconv", "missing-text-converter"],
        );
        let full = PathScope::new(vec![root.clone()], vec![root.join(".git")]);
        let cwd = root.join("src");
        let input = GitDiffInput { cwd: cwd.clone() };
        let commands = CommandScope {
            allowed_programs: vec!["git".into()],
            maximum_seconds: 0,
        };
        let sink = ClosureSink(|media_type: String, _, bytes: Vec<u8>| async move {
            Ok(ArtifactRef {
                id: ArtifactId::new(),
                media_type,
                byte_length: bytes.len() as u64,
                sha256: hex::encode(Sha256::digest(&bytes)),
                sensitivity: DataClassification::Internal,
            })
        });
        let diff = GitDiff::execute_scoped(&input, &full, &full, &commands, &sink, RunId::new())
            .await
            .unwrap();
        assert!(diff.diff.contains("+tracked change"));
        let custom = PathScope::new(vec![root.clone()], vec![root.join("private")]);
        let repo = GitDiffInput { cwd: root.clone() };
        let index = root.join(".git/index");
        let initial_index = fs::read(&index).unwrap();
        assert!(matches!(
            GitDiff::capture_workflow(
                &repo,
                &full,
                &custom,
                &commands,
                &sink,
                RunId::new(),
                "unread"
            )
            .await,
            Err(ToolError::PartialDiffReadScope)
        ));
        assert_eq!(fs::read(index).unwrap(), initial_index);
        let (tracked_only, _, omissions) = GitDiff::review(
            &repo,
            &full,
            &custom,
            &commands,
            &sink,
            RunId::new(),
            &[],
            None,
        )
        .await
        .unwrap();
        assert!(tracked_only.is_empty);
        assert_eq!(
            omissions,
            [format!(
                "tracked changes: {}",
                ToolError::PartialDiffReadScope
            )]
        );
        for restricted in [&custom, &PathScope::new(vec![cwd.clone()], vec![])] {
            let error =
                GitDiff::execute_scoped(&input, &full, restricted, &commands, &sink, RunId::new())
                    .await
                    .unwrap_err();
            assert!(matches!(error, ToolError::PartialDiffReadScope));
        }
        let (diff, paths, omissions) = GitDiff::review(
            &GitDiffInput { cwd: root.clone() },
            &full,
            &custom,
            &commands,
            &sink,
            RunId::new(),
            &[root.join("src/new")],
            None,
        )
        .await
        .unwrap();
        assert_eq!(paths, ["src/new"]);
        assert!(diff.diff.contains("+created content") && !diff.diff.contains("tracked change"));
        assert_eq!(
            omissions,
            [format!(
                "tracked changes: {}",
                ToolError::PartialDiffReadScope
            )]
        );
    }

    #[tokio::test]
    async fn only_touched_regular_nonignored_files_enter_an_applicable_patch() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let clean = tempfile::tempdir().unwrap();
        git_in(&root, &["init", "-q"]);
        fs::write(root.join(".gitignore"), "*.log\n").unwrap();
        fs::write(root.join("staged"), "already in index").unwrap();
        git_in(&root, &["add", "--", "staged", ".gitignore"]);
        let index = root.join(".git/index");
        let initial_index = fs::read(&index).unwrap();
        fs::create_dir(root.join("src")).unwrap();
        let names = [
            "src/entry point",
            "empty",
            "data.bin",
            "deleted",
            "denied",
            "excluded.log",
            "staged",
            "link",
            "hard",
            "oversize",
            "-",
        ];
        fs::write(root.join(names[0]), "hello\n").unwrap();
        fs::set_permissions(root.join(names[0]), fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(root.join("empty"), "").unwrap();
        fs::write(root.join("data.bin"), b"A\0B").unwrap();
        fs::write(root.join("denied"), "PRIVATE").unwrap();
        fs::write(root.join("excluded.log"), "PRIVATE").unwrap();
        fs::write(root.join("other"), "PRIVATE").unwrap();
        fs::write(root.join("-"), "dash filename").unwrap();
        fs::File::create(root.join("oversize"))
            .unwrap()
            .set_len(MAX_GIT_DIFF_BYTES as u64 + 1)
            .unwrap();
        fs::write(root.join("staged"), "modified after staging\n").unwrap();
        symlink(root.join("other"), root.join("link")).unwrap();
        fs::hard_link(root.join("other"), root.join("hard")).unwrap();
        let candidates = names.iter().map(|name| root.join(name)).collect::<Vec<_>>();
        let scope = PathScope::new(vec![root.clone()], vec![root.join("denied")]);
        let mut patch =
            super::super::tracked_diff(&root, &PathScope::new(vec![root.clone()], vec![]))
                .await
                .unwrap();
        let tracked = patch.clone();
        assert!(String::from_utf8_lossy(&tracked).contains("+modified after staging"));
        let mut omissions = Vec::new();
        let captured =
            append_untracked(&mut patch, &root, &scope, &candidates, &mut omissions, None)
                .await
                .unwrap();
        assert!(omissions.iter().any(|reason| reason.starts_with("denied:")));
        assert!(omissions
            .iter()
            .any(|reason| reason.starts_with("oversize:")));
        assert!(patch.starts_with(&tracked));
        assert_eq!(captured, ["-", "data.bin", "empty", "src/entry point"]);
        assert_eq!(fs::read(index).unwrap(), initial_index);
        assert!(!String::from_utf8_lossy(&patch).contains("PRIVATE"));
        let patch_path = clean.path().join("changes.diff");
        fs::write(clean.path().join("staged"), "already in index").unwrap();
        fs::write(&patch_path, patch).unwrap();
        git_in(clean.path(), &["apply", "--binary", "changes.diff"]);
        assert_eq!(fs::read(clean.path().join("data.bin")).unwrap(), b"A\0B");
        assert_eq!(fs::read(clean.path().join("empty")).unwrap(), b"");
        assert_eq!(fs::read(clean.path().join("-")).unwrap(), b"dash filename");
        let script = clean.path().join("src/entry point");
        assert_eq!(fs::read(&script).unwrap(), b"hello\n");
        assert_ne!(
            fs::metadata(script).unwrap().permissions().mode() & 0o100,
            0
        );
    }
}
