use super::*;
use std::fs;

#[test]
fn browsing_is_relative_and_previews_stop_at_a_utf8_boundary() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::create_dir(root.join(".git")).unwrap();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("bin"), b"\0data").unwrap();
    let source = "x".repeat(PREVIEW_BYTES as usize - 1);
    fs::write(root.join("src/code"), format!("{source}€")).unwrap();
    let listing = list(root, "").unwrap();
    assert_eq!(listing.entries.len(), 2);
    assert_eq!(listing.entries[0].name, "src");
    assert!(listing.entries[0].directory);
    let preview = read(root, "src/code").unwrap();
    assert!(preview.truncated);
    assert_eq!(preview.text, source);
    for path in [
        "",
        "bin",
        "src",
        "/etc/hosts",
        ".git/config",
        ".GIT/config",
        "src/../bin",
        "C:\\x",
    ] {
        assert!(read(root, path).is_err(), "{path}");
    }
}

#[cfg(unix)]
#[test]
fn links_are_never_a_route_out_of_the_checkout() {
    use std::os::unix::fs::symlink;
    let checkout = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let root = checkout.path();
    let outside = other.path().join("outside");
    fs::write(&outside, "not in the repository").unwrap();
    symlink(other.path(), root.join("folder")).unwrap();
    symlink(&outside, root.join("file")).unwrap();
    fs::hard_link(&outside, root.join("hard-link")).unwrap();
    assert!(list(root, "folder").is_err());
    for path in ["folder/outside", "file", "hard-link"] {
        assert!(read(root, path).is_err());
    }
}

fn run(root: &Path, args: &[&str]) {
    let status = git::command(root)
        .into_std()
        .args([
            "-c",
            "user.name=Tester",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .status()
        .unwrap();
    assert!(status.success(), "{args:?}");
}

#[tokio::test]
async fn compare_refs_excludes_uncommitted_changes_and_rejects_options() {
    let checkout = tempfile::tempdir().unwrap();
    let root = checkout.path();
    run(root, &["init", "-q", "-b", "main"]);
    let path = root.join("answer.txt");
    fs::write(&path, "first\n").unwrap();
    run(root, &["add", "answer.txt"]);
    run(root, &["commit", "-qm", "first"]);
    run(root, &["checkout", "-qb", "feature"]);
    fs::write(&path, "second\n").unwrap();
    run(root, &["commit", "-qam", "second"]);
    fs::write(&path, "third\n").unwrap();
    let branch = compare_refs(root, "main".into(), None).await.unwrap();
    let commits = compare_refs(root, "main".into(), Some("feature".into()))
        .await
        .unwrap();
    assert_eq!(branch, commits);
    assert!(branch.contains("+second") && !branch.contains("third"));
    assert!(compare_refs(root, "--output".into(), None).await.is_err());
}

#[tokio::test]
async fn git_reads_both_versions_and_never_runs_checkout_filters() {
    let checkout = tempfile::tempdir().unwrap();
    let root = checkout.path();
    run(root, &["init", "-q"]);
    let file = root.join("sample file");
    fs::write(&file, "first\n").unwrap();
    run(root, &["add", "--", "sample file"]);
    assert!(git::diff(root, "sample file", true)
        .await
        .unwrap()
        .contains("+first"));
    run(root, &["commit", "-qm", "first"]);
    fs::write(&file, "index\n").unwrap();
    run(root, &["add", "--", "sample file"]);
    fs::write(&file, "working tree\n").unwrap();
    fs::create_dir(root.join("nested")).unwrap();
    run(&root.join("nested"), &["init", "-q"]);
    fs::write(root.join(".gitattributes"), "* filter=marker diff=marker\n").unwrap();
    for key in [
        "filter.marker.clean",
        "diff.marker.textconv",
        "diff.external",
        "core.fsmonitor",
    ] {
        run(root, &["config", key, "touch FILTER_RAN; cat"]);
    }
    let index = fs::read(root.join(".git/index")).unwrap();
    let entries = git::changes(root).await.unwrap();
    assert!(entries
        .iter()
        .any(|c| c.path == ".gitattributes" && c.status == '?'));
    for (staged, line) in [(true, "+index"), (false, "+working tree")] {
        assert!(entries
            .iter()
            .any(|c| c.path == "sample file" && c.staged == staged && c.status == 'M'));
        let diff = git::diff(root, "sample file", staged).await.unwrap();
        assert!(diff.contains(line), "{diff}");
    }
    assert!(git::diff(root, "../outside", false).await.is_err());
    fs::remove_file(&file).unwrap();
    assert!(git::diff(root, "sample file", false)
        .await
        .unwrap()
        .contains("-index"));
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root.join(".git/config"), &file).unwrap();
        assert!(git::diff(root, "sample file", false).await.is_err());
    }
    assert!(!root.join("FILTER_RAN").exists());
    assert_eq!(fs::read(root.join(".git/index")).unwrap(), index);
}

#[test]
fn editor_compares_before_replacing_and_refuses_truncated_text_and_links() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::create_dir(root.join("src")).unwrap();
    let file = root.join("src/example");
    fs::write(&file, "old\r\n").unwrap();
    editor::save(root, "src/example", "old\r\n", "updated\r\n").unwrap();
    assert!(editor::save(root, "src/example", "old\r\n", "stale").is_err());
    assert!(editor::save(root, "../example", "", "invalid").is_err());
    assert!(editor::save(root, "src/example", "updated\r\n", "n\0ul").is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), "updated\r\n");
    assert_eq!(list(root, "src").unwrap().entries.len(), 1);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("src/example", root.join("linked")).unwrap();
        assert!(editor::save(root, "linked", "updated\r\n", "new").is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "updated\r\n");
    }
    let prefix = "x".repeat(PREVIEW_BYTES as usize);
    fs::write(&file, format!("{prefix}more")).unwrap();
    assert!(editor::save(root, "src/example", &prefix, "short").is_err());
}

fn request(action: GitAction, status: char, expected: &str) -> GitRequest {
    GitRequest {
        path: "sample file".to_owned(),
        action,
        status,
        expected: expected.to_owned(),
        confirmed: false,
    }
}

#[tokio::test]
async fn stage_and_unstage_only_the_reviewed_path_in_an_unborn_repository() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    run(root, &["init", "-q"]);
    fs::write(root.join("sample file"), "first\n").unwrap();
    fs::write(root.join("other"), "preserve").unwrap();
    fs::write(root.join(".gitattributes"), "* filter=marker\n").unwrap();
    run(
        root,
        &["config", "filter.marker.clean", "touch FILTER_RAN; cat"],
    );
    git::apply(root, request(GitAction::Stage, '?', "first\n"))
        .await
        .unwrap();
    let diff = git::diff(root, "sample file", true).await.unwrap();
    assert!(diff.contains("+first"));
    assert!(git::diff(root, "other", true).await.unwrap().is_empty());
    git::apply(root, request(GitAction::Unstage, 'A', &diff))
        .await
        .unwrap();
    assert!(git::diff(root, "sample file", true)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        fs::read_to_string(root.join("sample file")).unwrap(),
        "first\n"
    );
    assert!(!root.join("FILTER_RAN").exists());
}

#[tokio::test]
async fn revert_requires_confirmation_and_current_diff_and_keeps_staged_work() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let file = root.join("sample file");
    run(root, &["init", "-q"]);
    fs::write(&file, "head\n").unwrap();
    run(root, &["add", "--", "sample file"]);
    run(root, &["commit", "-qm", "first"]);
    fs::write(&file, "index\n").unwrap();
    let index = git::diff(root, "sample file", false).await.unwrap();
    git::apply(root, request(GitAction::Stage, 'M', &index))
        .await
        .unwrap();
    fs::write(&file, "working\n").unwrap();
    let old = git::diff(root, "sample file", false).await.unwrap();
    assert!(git::apply(root, request(GitAction::Revert, 'M', &old))
        .await
        .is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), "working\n");
    fs::write(&file, "concurrent\n").unwrap();
    let revert = |expected: &str| GitRequest {
        confirmed: true,
        ..request(GitAction::Revert, 'M', expected)
    };
    assert!(git::apply(root, revert(&old)).await.is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), "concurrent\n");
    let fresh = git::diff(root, "sample file", false).await.unwrap();
    git::apply(root, revert(&fresh)).await.unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), "index\n");
    assert!(git::diff(root, "sample file", true)
        .await
        .unwrap()
        .contains("+index"));
    let new_file = GitRequest {
        confirmed: true,
        ..request(GitAction::Revert, '?', "index\n")
    };
    assert!(git::apply(root, new_file).await.is_err());
}
