mod journal;
use super::selection::chunks;
use super::{git, scratch, tree, version, Review, Scratch, WRITES};
use crate::workspace_files::{regular_file, validate};
use anyhow::{ensure, Context, Result};
use journal::{Journal, Pending};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::time::{SystemTime, UNIX_EPOCH};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
};

#[derive(Deserialize, Serialize, Default, Clone, Copy, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Status {
    Interrupted,
    #[default]
    Applied,
    Archived,
    Undone,
}

#[derive(Deserialize, Serialize)]
struct Mark {
    #[serde(default)]
    id: String,
    #[serde(default)]
    at: u64,
    #[serde(default)]
    status: Status,
    #[serde(default)]
    hashes: BTreeMap<String, String>,
    #[serde(default)]
    reverted: BTreeSet<String>,
    head: String,
    version: String,
    after: BTreeMap<String, Option<String>>,
}

pub(super) fn location(root: &Path) -> Result<PathBuf> {
    let key = hex::encode(Sha256::digest(root.as_os_str().as_encoded_bytes()));
    Ok(crate::runtime_paths::resolve()?
        .data_dir
        .join("agent-checkpoints")
        .join(format!("{key}.json")))
}

fn fingerprint(root: &Path, path: &str) -> Result<Option<String>> {
    validate(path)?;
    let mut file = match regular_file(root, path) {
        Ok(file) => file,
        Err(e)
            if e.downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == ErrorKind::NotFound) =>
        {
            return Ok(None)
        }
        Err(e) => return Err(e),
    };
    let mut hash = Sha256::new();
    let meta = file.metadata()?;
    ensure!(
        meta.len() <= 32 * 1024 * 1024,
        "Agent checkpoint files must fit within 32 MiB each."
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        hash.update((meta.permissions().mode() & 0o111).to_le_bytes());
    }
    let mut bytes = [0u8; 65536];
    loop {
        let count = file.read(&mut bytes)?;
        if count == 0 {
            break;
        }
        hash.update(&bytes[..count]);
    }
    Ok(Some(hex::encode(hash.finalize())))
}

fn section_hashes(
    root: &Path,
    head: &str,
    names: &[String],
    patch: &str,
) -> Result<BTreeMap<String, String>> {
    let sections = chunks(patch, "\ndiff --git ");
    ensure!(
        !patch.is_empty() && sections.len() == names.len(),
        "Checkpoint no longer matches working changes."
    );
    Ok(names
        .iter()
        .cloned()
        .zip(
            sections
                .into_iter()
                .map(|section| version(root, head, section)),
        )
        .collect())
}

pub(super) async fn prepare(
    file: &Path,
    root: &Path,
    scratch: &Scratch,
    review: &Review,
) -> Result<Pending> {
    let journal = Journal::read(file)?;
    let names = scratch.paths().await?;
    let hashes = section_hashes(root, &scratch.head, &names, &review.patch)?;
    let candidate = scratch.export().await?;
    let mut after = BTreeMap::new();
    for name in names {
        let digest = fingerprint(candidate.path(), &name)?;
        after.insert(name, digest);
    }
    let mark = Mark {
        id: codypendent_protocol::SessionId::new().to_string(),
        at: SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs(),
        status: Status::Interrupted,
        hashes,
        reverted: BTreeSet::new(),
        head: scratch.head.clone(),
        version: review.version.clone(),
        after,
    };
    journal.start(file, mark)
}

#[derive(Serialize)]
pub(super) struct Entry {
    id: String,
    at: u64,
    head: String,
    version: String,
    status: Status,
    files: BTreeMap<String, &'static str>,
    selective: bool,
}

struct Checkout<'a> {
    root: &'a Path,
    head: String,
    staged: BTreeSet<String>,
}

impl<'a> Checkout<'a> {
    async fn read(root: &'a Path) -> Result<Self> {
        let head = scratch::head(root).await?;
        let staged = git::changes(root)
            .await?
            .into_iter()
            .filter(|c| c.staged)
            .map(|c| c.path)
            .collect();
        Ok(Self { root, head, staged })
    }

    fn state(&self, mark: &Mark, path: &str) -> &'static str {
        if mark.reverted.contains(path) {
            return "undone";
        }
        if mark.status != Status::Applied {
            return "inactive";
        }
        if self.head != mark.head {
            return "head_changed";
        }
        if self.staged.contains(path) {
            return "staged";
        }
        match fingerprint(self.root, path) {
            Ok(actual) if mark.after.get(path) == Some(&actual) => "ready",
            Ok(_) => "edited",
            Err(_) => "unavailable",
        }
    }

    fn verify(&self, mark: &Mark, paths: &[String]) -> Result<()> {
        ensure!(
            self.head == mark.head,
            "HEAD changed since this patch was applied."
        );
        for path in paths {
            let state = self.state(mark, path);
            ensure!(state=="ready","Cannot undo {path} ({state}). Refresh checkpoint history and select unchanged files.");
        }
        Ok(())
    }
}

impl Mark {
    fn validate(&self) -> Result<()> {
        ensure!(
            !self.id.is_empty() && (1..=128).contains(&self.after.len()),
            "Invalid checkpoint metadata."
        );
        ensure!(
            self.hashes.is_empty() || self.hashes.keys().eq(self.after.keys()),
            "Invalid checkpoint hashes."
        );
        for path in self.after.keys() {
            validate(path)?;
        }
        Ok(())
    }

    fn choose(&self, selection: Option<(&str, &[String])>) -> Result<Vec<String>> {
        ensure!(
            self.status == Status::Applied,
            "Checkpoint is no longer active."
        );
        let remaining: Vec<_> = self
            .after
            .keys()
            .filter(|p| !self.reverted.contains(*p))
            .cloned()
            .collect();
        let Some((id, paths)) = selection else {
            return Ok(remaining);
        };
        ensure!(
            id == self.id && (1..=remaining.len()).contains(&paths.len()),
            "Select files in the current checkpoint."
        );
        let selected: BTreeSet<_> = paths.iter().cloned().collect();
        ensure!(
            selected.len() == paths.len() && selected.iter().all(|p| remaining.contains(p)),
            "Invalid checkpoint selection."
        );
        ensure!(
            !self.hashes.is_empty() || selected.len() == remaining.len(),
            "Older checkpoints must be undone together."
        );
        Ok(selected.into_iter().collect())
    }

    async fn preview(&self, root: &Path, paths: &[String]) -> Result<(String, String)> {
        Checkout::read(root).await?.verify(self, paths)?;
        let scratch = Scratch::new(root).await?;
        ensure!(
            scratch.head == self.head,
            "HEAD changed. Refresh the checkout."
        );
        let patch = scratch.working_patch(root, paths).await?;
        let names = scratch.paths().await?;
        let hashes = section_hashes(root, &self.head, &names, &patch)?;
        ensure!(
            names.len() == paths.len() && names.iter().all(|p| paths.contains(p)),
            "Working paths changed."
        );
        if self.hashes.is_empty() {
            ensure!(
                version(root, &self.head, &patch) == self.version,
                "The working changes no longer match the tested patch."
            );
        } else {
            ensure!(
                hashes
                    .iter()
                    .all(|(path, hash)| self.hashes.get(path) == Some(hash)),
                "The selected files no longer match the tested patch."
            );
        }
        let key = version(root, &format!("{}:{}", self.head, self.id), &patch);
        Ok((patch, key))
    }
}

pub(super) async fn history(root: &Path, file: &Path) -> Result<Review> {
    let _guard = WRITES.lock().await;
    let journal = Journal::read(file)?;
    let checkout = Checkout::read(root).await?;
    let mut history = Vec::new();
    for mark in journal.entries {
        let files = mark
            .after
            .keys()
            .map(|name| (name.clone(), checkout.state(&mark, name)))
            .collect();
        history.push(Entry {
            id: mark.id,
            at: mark.at,
            head: mark.head,
            version: mark.version,
            status: mark.status,
            files,
            selective: !mark.hashes.is_empty(),
        });
    }
    Ok(Review {
        history,
        ..Review::default()
    })
}

pub(super) async fn review(root: &Path, file: &Path, undo: Option<(&str, bool)>) -> Result<Review> {
    select(root, file, None, undo).await
}

pub(super) async fn select(
    root: &Path,
    file: &Path,
    selection: Option<(&str, &[String])>,
    undo: Option<(&str, bool)>,
) -> Result<Review> {
    let _guard = WRITES.lock().await;
    let mut journal = Journal::read(file)?;
    let Some(mark) = journal
        .entries
        .first_mut()
        .filter(|mark| mark.status == Status::Applied)
    else {
        ensure!(
            undo.is_none() && selection.is_none(),
            "Checkpoint no longer available."
        );
        return Ok(Review::default());
    };
    let paths = mark.choose(selection)?;
    let (patch, version) = mark.preview(root, &paths).await?;
    if let Some((expected, confirmed)) = undo {
        ensure!(
            confirmed && expected == version,
            "Preview the selected checkpoint files and confirm undo."
        );
        tree::apply_patch(root, &patch, false, true, true).await?;
        mark.reverted.extend(paths.iter().cloned());
        if mark.reverted.len() == mark.after.len() {
            mark.status = Status::Undone;
        }
        let updated = journal.stage(file)?;
        let previous = Journal::read(file)?;
        let current = previous.entries.first().context("Checkpoint expired.")?;
        ensure!(
            current.id == journal.entries[0].id,
            "Checkpoint changed during review."
        );
        Checkout::read(root).await?.verify(current, &paths)?;
        tree::apply_patch(root, &patch, false, true, false).await?;
        updated
            .persist(file)
            .context("Undo completed but the checkpoint history could not be updated.")?;
    }
    Ok(Review {
        version,
        patch,
        applied: undo.is_some(),
        ..Review::default()
    })
}
