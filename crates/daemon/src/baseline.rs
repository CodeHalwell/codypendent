//! Per-checkout user choice for the first isolated Build of a session.
//! Stored outside the checkout so repository contents cannot opt into reading local edits.
use anyhow::{ensure, Result};
use sha2::{Digest, Sha256};
use std::{
    io::Write,
    path::{Path, PathBuf},
};

fn location(data_dir: &Path, repository: &Path) -> Result<PathBuf> {
    let canonical = repository.canonicalize()?;
    ensure!(canonical.is_dir(), "Select a repository directory");
    let id = hex::encode(Sha256::digest(canonical.as_os_str().as_encoded_bytes()));
    Ok(data_dir.join("workspace-baselines").join(id))
}

pub fn get(data_dir: &Path, repository: &Path) -> Result<String> {
    match std::fs::read_to_string(location(data_dir, repository)?) {
        Ok(value) => {
            ensure!(
                matches!(value.as_str(), "head" | "working-copy"),
                "Invalid workspace baseline. Select head or working-copy again."
            );
            Ok(value)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok("head".into()),
        Err(error) => Err(error.into()),
    }
}

pub fn set(data_dir: &Path, repository: &Path, selection: &str) -> Result<()> {
    ensure!(
        matches!(selection, "head" | "working-copy"),
        "Choose head or working-copy"
    );
    let path = location(data_dir, repository)?;
    let parent = path.parent().expect("baseline directory");
    std::fs::create_dir_all(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(selection.as_bytes())?;
    file.as_file().sync_all()?;
    file.persist(&path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn opt_in_is_local_to_one_checkout() {
        let config = tempfile::tempdir().unwrap();
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        set(config.path(), a.path(), "working-copy").unwrap();
        assert_eq!(
            get(config.path(), &a.path().join(".")).unwrap(),
            "working-copy"
        );
        assert_eq!(get(config.path(), b.path()).unwrap(), "head");
        assert!(set(config.path(), a.path(), "all").is_err());
        set(config.path(), a.path(), "head").unwrap();
        assert_eq!(get(config.path(), a.path()).unwrap(), "head");
    }
}
