//! Give Git a private repository with just the selected checkout's HEAD, index,
//! objects and work tree. Even status can run clean filters from local config.
use super::{validate, Change, GitAction, GitRequest};
use anyhow::{bail, ensure, Context, Result};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::process::Command;

pub(super) fn command(root: &Path) -> Command {
    let mut git = Command::new("git");
    #[cfg(windows)]
    git.creation_flags(0x08000000);
    for (key, _) in std::env::vars_os() {
        if key
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("GIT_")
        {
            git.env_remove(key);
        }
    }
    git.current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .args([
            "--no-pager",
            "--no-optional-locks",
            "--literal-pathspecs",
            "-c",
            "core.fsmonitor=false",
        ]);
    git
}

pub(super) async fn capture(cmd: &mut Command, limit: u64, allow_unborn: bool) -> Result<String> {
    tokio::time::timeout(Duration::from_secs(12), async {
        let mut child = cmd.spawn().context("Could not start Git")?;
        let mut output = Vec::new();
        child
            .stdout
            .take()
            .context("Missing Git output")?
            .take(limit + 1)
            .read_to_end(&mut output)
            .await?;
        ensure!(
            output.len() <= limit as usize,
            "Git output is too large for a preview"
        );
        let status = child.wait().await?;
        ensure!(
            status.success() || (allow_unborn && status.code() == Some(1)),
            "Git could not complete the operation in this checkout"
        );
        String::from_utf8(output).context("Git returned non-UTF-8 data")
    })
    .await
    .context("Git did not respond within 12 seconds")?
}

pub(super) async fn snapshot(root: &Path, args: &[&str], limit: u64) -> Result<String> {
    let paths = capture(
        command(root).args([
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "index",
            "--git-path",
            "objects",
            "--show-toplevel",
            "--show-object-format",
            "--verify",
            "--quiet",
            "HEAD",
        ]),
        16 * 1024,
        true,
    )
    .await?;
    let fields: Vec<_> = paths.lines().collect();
    let [index, objects, worktree, format, rest @ ..] = fields.as_slice() else {
        bail!("Could not resolve the checkout's Git paths");
    };
    ensure!(
        Path::new(index).is_absolute() && Path::new(objects).is_absolute(),
        "Unrecognised Git paths"
    );
    ensure!(
        Path::new(worktree).canonicalize()? == root.canonicalize()?,
        "Select the root of the Git checkout"
    );
    let length = match *format {
        "sha1" => 40,
        "sha256" => 64,
        _ => bail!("Unknown Git object format"),
    };
    let head = match rest {
        [] => "ref: refs/heads/unborn",
        [hash] if hash.len() == length && hash.bytes().all(|b| b.is_ascii_hexdigit()) => *hash,
        _ => bail!("Invalid Git HEAD"),
    };
    let isolated = tempfile::tempdir()?;
    let dir = isolated.path();
    std::fs::create_dir(dir.join("refs"))?;
    std::fs::write(dir.join("HEAD"), format!("{head}\n"))?;
    if *format == "sha256" {
        std::fs::write(
            dir.join("config"),
            "[core]\nrepositoryformatversion = 1\n[extensions]\nobjectformat = sha256\n",
        )?;
    }
    capture(
        command(root)
            .env("GIT_DIR", dir)
            .env("GIT_WORK_TREE", root)
            .env("GIT_INDEX_FILE", index)
            .env("GIT_OBJECT_DIRECTORY", objects)
            .args(args),
        limit,
        false,
    )
    .await
}

pub(super) async fn changes(root: &Path) -> Result<Vec<Change>> {
    let output = snapshot(
        root,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--no-renames",
            "--ignore-submodules=all",
        ],
        512 * 1024,
    )
    .await?;
    let mut changes = vec![];
    for row in output.split_terminator('\0') {
        let flags = row
            .get(..2)
            .filter(|s| s.is_ascii())
            .context("Malformed Git status")?;
        // A nested repository ends with '/'. Unsupported names remain visible
        // here, but the read and diff commands validate each path before use.
        let path = row[2..]
            .strip_prefix(' ')
            .context("Malformed Git path")?
            .trim_end_matches('/');
        for (i, status) in flags.chars().enumerate() {
            if status != ' ' && !(i == 0 && status == '?') {
                changes.push(Change {
                    path: path.to_owned(),
                    staged: i == 0,
                    status,
                });
            }
        }
        ensure!(
            changes.len() <= 4096,
            "More than 4,096 changes. Narrow the checkout to review them."
        );
    }
    Ok(changes)
}

pub(super) async fn diff(root: &Path, path: &str, staged: bool) -> Result<String> {
    validate(path)?;
    if !staged {
        // A missing file is a valid deletion. Links and special files are not.
        if let Err(error) = super::regular_file(root, path) {
            let deleted = error
                .downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound);
            if !deleted {
                return Err(error);
            }
        }
    }
    let mut args = vec![
        "diff",
        "--full-index",
        "--no-ext-diff",
        "--no-textconv",
        "--no-color",
        "--no-renames",
        "--ignore-submodules=all",
    ];
    if staged {
        args.push("--cached");
    }
    args.extend(["--", path]);
    snapshot(root, &args, 1_000_000).await
}

async fn check_index(root: &Path, path: &str) -> Result<()> {
    let entries = snapshot(root, &["ls-files", "--stage", "-z", "--", path], 8192).await?;
    for entry in entries.split_terminator('\0') {
        let (record, indexed) = entry.split_once('\t').context("Invalid index record")?;
        ensure!(
            indexed == path
                && (record.starts_with("100644 ") || record.starts_with("100755 "))
                && record.ends_with(" 0"),
            "Only regular, conflict-free files can be changed here."
        );
    }
    Ok(())
}

pub(super) async fn check_review(root: &Path, request: &GitRequest) -> Result<()> {
    let path = &request.path;
    validate(path)?;
    let staged = matches!(request.action, GitAction::Unstage);
    let current = changes(root).await?;
    ensure!(
        current
            .iter()
            .any(|c| c.path == *path && c.staged == staged && c.status == request.status),
        "This change is no longer current. Refresh changes and try again."
    );
    check_index(root, path).await?;
    let reviewed = if request.status == '?' {
        let preview = super::read(root, path)?;
        ensure!(!preview.truncated, "Cannot stage an incomplete preview");
        preview.text
    } else {
        let patch = diff(root, path, staged).await?;
        ensure!(!patch.is_empty(), "No changes remain.");
        patch
    };
    ensure!(
        reviewed == request.expected,
        "This file changed after review. Refresh changes and try again."
    );
    Ok(())
}

pub(super) async fn apply(root: &Path, request: GitRequest) -> Result<()> {
    let path = request.path.as_str();
    let args = match request.action {
        GitAction::Stage if matches!(request.status, 'M' | 'D' | '?') => {
            vec!["update-index", "--add", "--remove", "--", path]
        }
        // With no explicit revision Git also supports the unborn branch.
        GitAction::Unstage if matches!(request.status, 'M' | 'D' | 'A') => {
            vec!["reset", "--quiet", "--", path]
        }
        GitAction::Revert if request.confirmed && matches!(request.status, 'M' | 'D') => {
            vec!["restore", "--worktree", "--", path]
        }
        _ => bail!("Unsupported or unconfirmed change"),
    };
    check_review(root, &request).await?;
    snapshot(root, &args, 8192).await?;
    Ok(())
}
