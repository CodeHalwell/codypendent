use super::{git, in_repository, GitAction, GitRequest, WRITES};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

fn isolate_hunk(patch: &str, hunk: usize, reverse: bool) -> Result<String> {
    let mut parts = patch.split("\n@@ ");
    let header = parts.next().context("Missing patch header")?;
    let block = parts.nth(hunk).context("No such change in this patch.")?;
    let (old, rest) = block.split_once(' ').context("Missing old hunk range")?;
    let (new, body) = rest.split_once(' ').context("Missing new hunk range")?;
    let (old_start, old_count) = range(old, '-')?;
    let (new_start, new_count) = range(new, '+')?;
    let start = if reverse { new_start } else { old_start };
    let headers = header
        .lines()
        .filter(|s| s.starts_with("--- ") || s.starts_with("+++ "))
        .collect::<Vec<_>>();
    ensure!(
        headers.len() == 2 && !headers.iter().any(|s| s.ends_with("/dev/null")),
        "Review the entire file instead."
    );
    let end = if block.ends_with('\n') { "" } else { "\n" };
    Ok(format!(
        "{}\n{}\n@@ -{start}{old_count} +{start}{new_count} {body}{end}",
        headers[0], headers[1]
    ))
}

fn range(value: &str, sign: char) -> Result<(&str, &str)> {
    let span = value.strip_prefix(sign).context("Invalid hunk range")?;
    Ok(span.split_at(span.find(',').unwrap_or(span.len())))
}

pub(super) async fn apply_patch(
    root: &Path,
    patch: &str,
    cached: bool,
    reverse: bool,
    check: bool,
) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("review.patch");
    std::fs::write(&path, patch)?;
    let mut args = vec!["apply", "--whitespace=nowarn"];
    if cached {
        args.push("--cached");
    }
    if reverse {
        args.push("--reverse");
    }
    if check {
        args.push("--check");
    }
    args.push(path.to_str().context("Invalid temporary path")?);
    git::snapshot(root, &args, 8192).await?;
    Ok(())
}

async fn change_hunk(root: &Path, request: GitRequest, hunk: usize) -> Result<()> {
    ensure!(
        request.status == 'M',
        "Hunk actions require a modified file."
    );
    let (cached, reverse) = match request.action {
        GitAction::Stage => (true, false),
        GitAction::Unstage => (true, true),
        GitAction::Revert => {
            ensure!(request.confirmed, "Confirm before reverting.");
            (false, true)
        }
    };
    git::check_review(root, &request).await?;
    let patch = isolate_hunk(&request.expected, hunk, reverse)?;
    apply_patch(root, &patch, cached, reverse, false).await
}

#[tauri::command]
pub(crate) async fn workspace_hunk<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    page_key: String,
    repository: String,
    request: GitRequest,
    hunk: usize,
) -> Result<(), String> {
    let _guard = WRITES.lock().await;
    crate::terminal::authorize(&webview, &page_key)?;
    let root = in_repository(repository, |root| Ok(root.to_path_buf())).await?;
    change_hunk(&root, request, hunk)
        .await
        .map_err(|e| e.to_string())
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Operation {
    Create,
    Switch,
    Delete,
}

#[derive(Deserialize)]
pub(crate) struct BranchEdit {
    action: Operation,
    name: String,
    expected: String,
}

#[derive(Serialize)]
pub(crate) struct Branches {
    current: String,
    names: Vec<String>,
    graph: String,
    version: String,
}

async fn read_git(root: &Path, args: &[&str]) -> Result<String> {
    git::capture(git::command(root).args(args), 512 * 1024, false).await
}

async fn branches(root: &Path) -> Result<Branches> {
    use sha2::{Digest, Sha256};
    let top = read_git(root, &["rev-parse", "--show-toplevel"]).await?;
    ensure!(
        Path::new(top.trim_end_matches(['\r', '\n'])).canonicalize()? == root.canonicalize()?,
        "Select the root checkout."
    );
    let refs = read_git(
        root,
        &[
            "for-each-ref",
            "--sort=refname",
            "--format=%(refname:strip=2) %(objectname)",
            "refs/heads",
        ],
    )
    .await?;
    let names = refs
        .lines()
        .filter_map(|line| line.split_once(' ').map(|(name, _)| name.to_owned()))
        .collect();
    let current = git::capture(
        git::command(root).args(["symbolic-ref", "--quiet", "--short", "HEAD"]),
        8192,
        true,
    )
    .await?
    .trim()
    .to_owned();
    let head = git::capture(
        git::command(root).args(["rev-parse", "--verify", "--quiet", "HEAD"]),
        128,
        true,
    )
    .await?;
    let graph = if head.is_empty() && refs.is_empty() {
        String::new()
    } else {
        read_git(
            root,
            &[
                "log",
                "--no-show-signature",
                "--no-color",
                "--graph",
                "--all",
                "--max-count=80",
                "--format=%h %d %s  · %an  %ar",
                "--",
            ],
        )
        .await?
    };
    let version = hex::encode(Sha256::digest(format!("{refs}\0{current}\0{head}")));
    Ok(Branches {
        current,
        names,
        graph,
        version,
    })
}

async fn update_branch(root: &Path, edit: BranchEdit) -> Result<()> {
    let before = branches(root).await?;
    ensure!(
        before.version == edit.expected,
        "Branches changed. Refresh the graph before continuing."
    );
    let name = edit.name.as_str();
    ensure!(
        !name.starts_with('-') && name.len() <= 250 && name != "HEAD",
        "Invalid branch name."
    );
    read_git(root, &["check-ref-format", &format!("refs/heads/{name}")])
        .await
        .context("Invalid branch name.")?;
    let exists = before.names.contains(&edit.name);
    let args = match edit.action {
        Operation::Create => {
            ensure!(!exists, "Branch already exists.");
            vec!["branch", "--no-track", "--", name]
        }
        Operation::Switch => {
            ensure!(
                exists && name != before.current,
                "Select another local branch."
            );
            ensure!(
                git::changes(root).await?.is_empty(),
                "Save or stash local changes before switching branches."
            );
            let filters = git::capture(
                git::command(root).args(["config", "--name-only", "--get-regexp", "^filter\\."]),
                16384,
                true,
            )
            .await?;
            ensure!(
                filters.is_empty(),
                "Switch branches in a terminal for repositories with custom filters."
            );
            vec![
                "switch",
                "--no-guess",
                "--no-overwrite-ignore",
                "--no-recurse-submodules",
                "--",
                name,
            ]
        }
        Operation::Delete => {
            ensure!(
                exists && name != before.current,
                "Select another local branch."
            );
            read_git(
                root,
                &[
                    "merge-base",
                    "--is-ancestor",
                    &format!("refs/heads/{name}"),
                    "HEAD",
                ],
            )
            .await
            .context("Only branches merged into HEAD can be deleted.")?;
            vec!["branch", "-d", "--", name]
        }
    };
    let empty = tempfile::tempdir()?;
    git::capture(
        git::command(root)
            .arg("-c")
            .arg(format!("core.hooksPath={}", empty.path().display()))
            .args(args),
        16384,
        false,
    )
    .await?;
    Ok(())
}

#[tauri::command]
pub(crate) async fn workspace_branches<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    page_key: String,
    repository: String,
    edit: Option<BranchEdit>,
) -> Result<Branches, String> {
    let _guard = WRITES.lock().await;
    crate::terminal::authorize(&webview, &page_key)?;
    let root = in_repository(repository, |root| Ok(root.to_path_buf())).await?;
    if let Some(edit) = edit {
        update_branch(&root, edit)
            .await
            .map_err(|e| format!("{e:#}"))?;
    }
    branches(&root).await.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn repo() -> tempfile::TempDir {
        let checkout = tempfile::tempdir().unwrap();
        let root = checkout.path();
        let code = (0..30).map(|i| format!("row {i}\n")).collect::<String>();
        fs::write(root.join("demo file"), code).unwrap();
        for args in [
            vec!["init", "-q", "-b", "primary"],
            vec!["add", "--", "demo file"],
            vec![
                "-c",
                "user.name=Tester",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "-qm",
                "Root",
            ],
        ] {
            assert!(git::command(root)
                .into_std()
                .args(args)
                .status()
                .unwrap()
                .success());
        }
        checkout
    }

    #[tokio::test]
    async fn hunk_changes_only_selected_lines_and_refuses_stale_diffs() {
        let checkout = repo();
        let root = checkout.path();
        let file = root.join("demo file");
        let original = fs::read_to_string(&file).unwrap();
        let first = original.replace("row 1\n", "one\ntwo\n");
        fs::write(&file, first.replace("row 27\n", "new\n")).unwrap();
        let patch = git::diff(root, "demo file", false).await.unwrap();
        let request = |action, expected: String| GitRequest {
            action,
            status: 'M',
            path: "demo file".into(),
            expected,
            confirmed: true,
        };
        change_hunk(root, request(GitAction::Stage, patch.clone()), 1)
            .await
            .unwrap();
        let staged = git::diff(root, "demo file", true).await.unwrap();
        assert!(staged.contains("+new") && !staged.contains("+one"));
        assert!(
            change_hunk(root, request(GitAction::Revert, patch.clone()), 0)
                .await
                .is_err()
        );
        change_hunk(root, request(GitAction::Unstage, staged), 0)
            .await
            .unwrap();
        change_hunk(root, request(GitAction::Revert, patch), 1)
            .await
            .unwrap();
        assert_eq!(fs::read_to_string(file).unwrap(), first);
    }

    #[tokio::test]
    async fn local_branches_check_versions_cleanliness_and_ancestry() {
        let checkout = repo();
        let root = checkout.path();
        let before = branches(root).await.unwrap();
        assert!(before.graph.contains("Root"));
        let edit = |action, expected: String, name: &str| BranchEdit {
            action,
            expected,
            name: name.into(),
        };
        update_branch(
            root,
            edit(Operation::Create, before.version.clone(), "other"),
        )
        .await
        .unwrap();
        assert!(
            update_branch(root, edit(Operation::Switch, before.version, "other"))
                .await
                .is_err()
        );
        let version = branches(root).await.unwrap().version;
        fs::write(root.join("keep"), "local").unwrap();
        assert!(
            update_branch(root, edit(Operation::Switch, version.clone(), "other"))
                .await
                .is_err()
        );
        fs::remove_file(root.join("keep")).unwrap();
        update_branch(root, edit(Operation::Switch, version, "other"))
            .await
            .unwrap();
        let current = branches(root).await.unwrap();
        assert_eq!(current.current, "other");
        update_branch(root, edit(Operation::Delete, current.version, "primary"))
            .await
            .unwrap();
        assert_eq!(branches(root).await.unwrap().names, ["other"]);
    }
}
