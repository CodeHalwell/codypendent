use super::Revision;
use crate::workspace_files::{validate, PREVIEW_BYTES};
use anyhow::{ensure, Context, Result};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::Mutex,
};

const MAX_BYTES: usize = 16 * 1024 * 1024;
static LOCK: Mutex<()> = Mutex::new(());

#[derive(Deserialize, Serialize)]
pub(crate) struct Draft {
    path: String,
    expected: String,
    text: String,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Request {
    Load,
    Enable,
    Forget,
    Write { drafts: Vec<Draft> },
}

#[derive(Serialize)]
pub(crate) struct State {
    enabled: bool,
    drafts: Vec<Draft>,
}

#[derive(Deserialize, Serialize)]
struct Entry {
    path: String,
    revision: Revision,
}

pub(super) struct Store {
    drafts: PathBuf,
    revisions: PathBuf,
}

fn read<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let metadata = path.symlink_metadata()?;
    ensure!(
        metadata.is_file() && metadata.len() <= MAX_BYTES as u64,
        "Invalid editor backup"
    );
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

fn write(path: &Path, value: &impl Serialize) -> Result<()> {
    let parent = path.parent().context("Invalid recovery path")?;
    fs::create_dir_all(parent)?;
    ensure!(
        parent.symlink_metadata()?.is_dir(),
        "Invalid recovery directory"
    );
    let data = serde_json::to_vec(value)?;
    ensure!(
        data.len() <= MAX_BYTES,
        "Draft recovery exceeds 16 MiB. Save or discard some edits."
    );
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(&data)?;
    temp.as_file().sync_all()?;
    temp.persist(path)?;
    Ok(())
}

pub(in crate::workspace_files) fn eligible(path: &str) -> bool {
    let path = path.to_lowercase();
    !path.split('/').any(|part| {
        part.starts_with('.')
            || part.contains("credentials")
            || part.contains("secret")
            || matches!(part, "id_rsa" | "id_ed25519" | "id_ecdsa")
            || part.ends_with(".pem")
            || part.ends_with(".key")
            || part.ends_with(".p12")
    })
}

fn validate_drafts(drafts: &[Draft]) -> Result<()> {
    ensure!(drafts.len() <= 64, "Recovery holds up to 64 drafts");
    for draft in drafts {
        validate(&draft.path)?;
        ensure!(
            eligible(&draft.path),
            "A hidden or sensitive file cannot be backed up"
        );
        ensure!(
            draft.expected.len() <= PREVIEW_BYTES as usize
                && draft.text.len() <= PREVIEW_BYTES as usize,
            "Draft exceeds 512 KiB"
        );
    }
    Ok(())
}

impl Store {
    pub(super) fn open(root: &Path) -> Result<Self> {
        let dir = crate::runtime_paths::resolve()?
            .data_dir
            .join("editor-recovery");
        Ok(Self::new(&dir, root))
    }

    fn new(dir: &Path, root: &Path) -> Self {
        let id = hex::encode(Sha256::digest(root.as_os_str().as_encoded_bytes()));
        Self {
            drafts: dir.join(format!("{id}.json")),
            revisions: dir.join(format!("{id}.history")),
        }
    }

    pub(super) fn update(&self, request: Request) -> Result<State> {
        let _lock = LOCK
            .lock()
            .map_err(|_| anyhow::anyhow!("Editor backup unavailable"))?;
        match request {
            Request::Forget => {
                for file in [&self.revisions, &self.drafts] {
                    if file.try_exists()? {
                        fs::remove_file(file)?;
                    }
                }
            }
            Request::Enable if !self.drafts.try_exists()? => {
                write(&self.drafts, &Vec::<Draft>::new())?
            }
            Request::Write { drafts } => {
                ensure!(self.drafts.try_exists()?, "Draft recovery is disabled");
                validate_drafts(&drafts)?;
                write(&self.drafts, &drafts)?;
                return Ok(State {
                    enabled: true,
                    drafts: vec![],
                });
            }
            _ => {}
        }
        let enabled = self.drafts.try_exists()?;
        let drafts: Vec<Draft> = if enabled {
            read(&self.drafts)?
        } else {
            Vec::new()
        };
        validate_drafts(&drafts)?;
        Ok(State { enabled, drafts })
    }

    fn entries(&self) -> Result<Vec<Entry>> {
        if !self.revisions.try_exists()? {
            return Ok(vec![]);
        }
        read(&self.revisions)
    }

    pub(super) fn record(&self, path: &str, revision: &Revision) -> Result<()> {
        let _lock = LOCK
            .lock()
            .map_err(|_| anyhow::anyhow!("History unavailable"))?;
        if !eligible(path) || !self.drafts.try_exists()? {
            return Ok(());
        }
        let mut entries = self.entries()?;
        entries.insert(
            0,
            Entry {
                path: path.into(),
                revision: revision.clone(),
            },
        );
        let mut count = 0;
        entries.retain(|entry| {
            if entry.path == path {
                count += 1;
            }
            entry.path != path || count <= 24
        });
        entries.truncate(512);
        while serde_json::to_vec(&entries)?.len() > MAX_BYTES {
            entries.pop();
        }
        write(&self.revisions, &entries)
    }

    pub(super) fn earlier(&self, path: &str, current: &mut Vec<Revision>) -> Result<()> {
        let _lock = LOCK
            .lock()
            .map_err(|_| anyhow::anyhow!("History unavailable"))?;
        if !eligible(path) || !self.drafts.try_exists()? {
            return Ok(());
        }
        for entry in self.entries()?.into_iter().filter(|e| e.path == path) {
            if current.len() >= 24 {
                break;
            }
            if !current.contains(&entry.revision) {
                current.push(entry.revision);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(path: &str) -> Request {
        Request::Write {
            drafts: vec![Draft {
                path: path.into(),
                expected: "old".into(),
                text: "new".into(),
            }],
        }
    }

    #[test]
    fn recovery_requires_opt_in_keeps_projects_separate_and_forgets() {
        let temp = tempfile::tempdir().unwrap();
        let open = |name| Store::new(temp.path(), Path::new(name));
        let store = open("A");
        let before = Revision {
            at: 1,
            text: "old".into(),
        };
        store.record("main.rs", &before).unwrap();
        assert!(!store.revisions.exists());
        assert!(store.update(edit("main.rs")).is_err());
        store.update(Request::Enable).unwrap();
        for path in [
            "../other",
            "/root/key",
            "api/.env",
            "private.pem",
            "secrets.toml",
        ] {
            assert!(store.update(edit(path)).is_err());
        }
        store.update(edit("main.rs")).unwrap();
        store.record("main.rs", &before).unwrap();
        assert!(!open("B").update(Request::Load).unwrap().enabled);
        assert_eq!(
            open("A").update(Request::Load).unwrap().drafts[0].text,
            "new"
        );
        let mut list = Vec::new();
        open("A").earlier("main.rs", &mut list).unwrap();
        open("A").earlier("main.rs", &mut list).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].text, "old");
        store.update(Request::Forget).unwrap();
        assert!(!store.drafts.exists() && !store.revisions.exists());
    }
}
