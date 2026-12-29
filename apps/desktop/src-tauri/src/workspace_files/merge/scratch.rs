use super::{Conflict, Resolution, Side};
use crate::workspace_files::{editor, git, read, validate};
use anyhow::{ensure, Context, Result};
use std::{collections::BTreeSet, fs, path::Path};
use tempfile::TempDir;

pub(super) struct Scratch {
    folder: TempDir,
    pub(super) head: String,
}

pub(super) async fn head(root: &Path) -> Result<String> {
    let output = run(root, &["rev-parse", "--verify", "HEAD"]).await?;
    let hash = output.trim();
    ensure!(
        matches!(hash.len(), 40 | 64) && hash.bytes().all(|b| b.is_ascii_hexdigit()),
        "Unexpected Git object ID."
    );
    Ok(hash.to_owned())
}

async fn run(root: &Path, args: &[&str]) -> Result<String> {
    git::capture(git::command(root).args(args), 1_000_000, false).await
}

impl Scratch {
    pub(super) async fn new(root: &Path) -> Result<Self> {
        let hash = head(root).await?;
        let objects = run(
            root,
            &[
                "rev-parse",
                "--path-format=absolute",
                "--git-path",
                "objects",
            ],
        )
        .await?;
        ensure!(
            objects.lines().count() == 1 && Path::new(objects.trim_end()).is_absolute(),
            "Unsupported Git objects path."
        );
        let folder = tempfile::tempdir()?;
        let work = folder.path();
        let format = if hash.len() == 64 {
            "--object-format=sha256"
        } else {
            "--object-format=sha1"
        };
        run(work, &["init", "-q", "--template=", format]).await?;
        fs::write(work.join(".git/objects/info/alternates"), objects)?;
        fs::write(work.join(".git/HEAD"), format!("{hash}\n"))?;
        run(work, &["read-tree", "HEAD"]).await?;
        run(work, &["checkout-index", "--all", "-u"]).await?;
        Ok(Self { folder, head: hash })
    }

    pub(super) fn path(&self) -> &Path {
        self.folder.path()
    }

    pub(super) async fn combine(
        &self,
        patch: &str,
        step: usize,
        resolutions: &[Resolution],
    ) -> Result<Vec<Conflict>> {
        let work = self.path();
        let file = work.join(".git/incoming.patch");
        fs::write(&file, patch)?;
        let args = [
            "apply",
            "--3way",
            "--index",
            "--whitespace=nowarn",
            ".git/incoming.patch",
        ];
        if run(work, &args).await.is_ok() {
            return Ok(Vec::new());
        }
        let conflicts = unmerged(work).await?;
        ensure!(!conflicts.is_empty(), "Agent patch {} could not be merged with this commit. Review its original diff or exclude it.", step + 1);
        let mut pending = Vec::new();
        for path in conflicts {
            let preview = read(work, &path)?;
            ensure!(
                !preview.truncated,
                "Conflict exceeds the 512 KB text limit."
            );
            let choice = resolutions
                .iter()
                .find(|r| r.step == step && r.path == path);
            if let Some(choice) = choice {
                resolve(work, choice, &preview.text).await?;
            } else {
                pending.push(Conflict {
                    step,
                    path,
                    text: preview.text,
                });
            }
        }
        Ok(pending)
    }

    pub(super) async fn paths(&self) -> Result<Vec<String>> {
        let paths = run(
            self.path(),
            &[
                "diff",
                "--cached",
                "--name-only",
                "--no-renames",
                "-z",
                "HEAD",
                "--",
            ],
        )
        .await?;
        let names: Vec<_> = paths.split_terminator('\0').map(String::from).collect();
        for path in &names {
            validate(path)?;
        }
        Ok(names)
    }

    pub(super) async fn restrict(&self, selected: String) -> Result<String> {
        let work = self.path();
        fs::write(work.join(".git/selected.patch"), selected)?;
        run(work, &["read-tree", "HEAD"]).await?;
        run(
            work,
            &[
                "apply",
                "--cached",
                "--whitespace=nowarn",
                ".git/selected.patch",
            ],
        )
        .await?;
        self.patch().await
    }

    pub(super) async fn working_patch(&self, root: &Path, paths: &[String]) -> Result<String> {
        let mut cmd = git::command(self.path());
        cmd.arg("--work-tree")
            .arg(root)
            .args(["add", "-f", "--"])
            .args(paths);
        git::capture(&mut cmd, 8192, false).await?;
        self.patch().await
    }

    pub(super) async fn patch(&self) -> Result<String> {
        let work = self.path();
        ensure!(
            unmerged(work).await?.is_empty(),
            "Resolve every conflict first."
        );
        self.paths().await?;
        let patch = run(
            work,
            &[
                "diff",
                "--cached",
                "--no-renames",
                "--full-index",
                "--no-color",
                "--no-textconv",
                "--no-ext-diff",
                "HEAD",
                "--",
            ],
        )
        .await?;
        ensure!(
            !patch.lines().any(|s| s.starts_with("Binary files ")
                || s.ends_with("mode 120000")
                || s.ends_with("mode 160000")),
            "Review binary files, symlinks and submodules separately."
        );
        Ok(patch)
    }

    pub(super) async fn export(&self) -> Result<TempDir> {
        let files = tempfile::tempdir()?;
        let dest = files.path().to_str().context("Invalid export path.")?;
        run(
            self.path(),
            &["checkout-index", "--all", &format!("--prefix={dest}/")],
        )
        .await?;
        Ok(files)
    }
}

async fn unmerged(work: &Path) -> Result<BTreeSet<String>> {
    let list = run(work, &["ls-files", "--unmerged", "-z"]).await?;
    let mut conflicts = BTreeSet::new();
    for row in list.split_terminator('\0') {
        let (_, path) = row.split_once('\t').context("Malformed conflict record.")?;
        validate(path)?;
        conflicts.insert(path.to_owned());
    }
    ensure!(
        conflicts.len() <= 24,
        "Too many conflicts. Choose fewer patches."
    );
    Ok(conflicts)
}

async fn resolve(work: &Path, resolution: &Resolution, current: &str) -> Result<()> {
    let path = resolution.path.as_str();
    match &resolution.side {
        Side::Manual { text } => {
            ensure!(
                !text.lines().any(|s| s.starts_with("<<<<<<< ")
                    || s.starts_with(">>>>>>> ")
                    || s == "======="),
                "Remove conflict markers before resolving {path}."
            );
            editor::save(work, path, current, text)?;
        }
        side => {
            let stage = if matches!(side, Side::Ours) {
                "--stage=2"
            } else {
                "--stage=3"
            };
            run(work, &["checkout-index", "-f", stage, "--", path]).await?;
        }
    }
    run(work, &["add", "--", path]).await?;
    Ok(())
}
