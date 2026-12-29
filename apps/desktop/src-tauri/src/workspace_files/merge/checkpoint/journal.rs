//! The journal is per checkout. It stores paths and hashes, never patch text,
//! prompts, test output or working-file contents.
use super::{Mark, Status};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{ErrorKind, Write},
    path::Path,
};
use tempfile::NamedTempFile;

const LIMIT: usize = 24;
const MAX_BYTES: usize = 4 * 1024 * 1024;

#[derive(Default, Deserialize, Serialize)]
pub(super) struct Journal {
    pub(super) entries: Vec<Mark>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Stored {
    History(Journal),
    Legacy(Mark),
}

fn stage(file: &Path, bytes: &[u8]) -> Result<NamedTempFile> {
    ensure!(
        bytes.len() <= MAX_BYTES,
        "Checkpoint metadata exceeds the history limit."
    );
    let dir = file.parent().context("Missing checkpoint folder.")?;
    fs::create_dir_all(dir)?;
    let mut tmp = NamedTempFile::new_in(dir)?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    Ok(tmp)
}

impl Journal {
    pub(super) fn read(file: &Path) -> Result<Self> {
        match file.symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Self::default()),
            Ok(meta) => ensure!(
                meta.is_file() && meta.len() <= MAX_BYTES as u64,
                "Invalid agent checkpoint."
            ),
            Err(e) => return Err(e.into()),
        }
        let journal = match serde_json::from_slice(&fs::read(file)?)? {
            Stored::Legacy(mut mark) => {
                mark.id = mark.version.clone();
                Self {
                    entries: vec![mark],
                }
            }
            Stored::History(history) => history,
        };
        ensure!(
            journal.entries.len() <= LIMIT,
            "Invalid checkpoint history."
        );
        for mark in &journal.entries {
            mark.validate()?;
        }
        Ok(journal)
    }

    pub(super) fn stage(&self, file: &Path) -> Result<NamedTempFile> {
        stage(file, &serde_json::to_vec(self)?)
    }

    pub(super) fn start(mut self, file: &Path, mark: Mark) -> Result<Pending> {
        // A fresh apply requires a clean tree. Earlier working files can no
        // longer be attributed to previous patches, even if bytes reappear.
        for prior in &mut self.entries {
            if prior.status == Status::Applied {
                prior.status = Status::Archived;
            }
        }
        self.entries.insert(0, mark);
        self.entries.truncate(LIMIT);
        while self.entries.len() > 1 && serde_json::to_vec(&self)?.len() > MAX_BYTES - 128 {
            self.entries.pop();
        }
        let pending = self.stage(file)?;
        self.entries[0].status = Status::Applied;
        let complete = self.stage(file)?;
        Ok(Pending { pending, complete })
    }
}

// Persist a non-actionable record before touching files. On failure or
// interrupted apply, an incomplete record cannot authorise rollback.
pub(in crate::workspace_files::merge) struct Pending {
    pending: NamedTempFile,
    complete: NamedTempFile,
}

impl Pending {
    pub(in crate::workspace_files::merge) fn begin(self, file: &Path) -> Result<NamedTempFile> {
        self.pending.persist(file)?;
        Ok(self.complete)
    }
}
