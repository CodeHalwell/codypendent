use anyhow::{bail, ensure, Context};
use sha2::{Digest, Sha256};
use std::fs;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::Path;

const NAME: &str = "codypendent-ui-worker-launcher";

fn private_directory(path: &Path) -> anyhow::Result<()> {
    match fs::DirBuilder::new().mode(0o700).create(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
            let meta = fs::symlink_metadata(path)?;
            ensure!(
                meta.is_dir() && meta.mode() & 0o022 == 0,
                "unprotected directory: {}",
                path.display()
            );
            Ok(())
        }
        Err(err) => Err(err.into()),
    }
}

fn read_launcher(path: &Path) -> anyhow::Result<Vec<u8>> {
    let meta = fs::symlink_metadata(path)?;
    ensure!(
        meta.is_file()
            && (1..=16 * 1024 * 1024).contains(&meta.len())
            && meta.mode() & 0o111 != 0
            && meta.mode() & 0o022 == 0,
        "invalid launcher: {}",
        path.display()
    );
    Ok(fs::read(path)?)
}

/// Provision only from the verified release archive, before swapping the app.
pub(super) fn install(app: &Path, home: &Path) -> anyhow::Result<()> {
    let source = app.join("Contents/MacOS").join(NAME);
    let bytes = read_launcher(&source).context("checking bundled UI launcher")?;
    let digest = hex::encode(Sha256::digest(&bytes));
    let mut directory = home.canonicalize()?;
    for child in [
        "Library",
        "Application Support",
        "codypendent",
        "launchers",
        &digest,
    ] {
        directory.push(child);
        private_directory(&directory)?;
    }
    let target = directory.join(NAME);
    if fs::symlink_metadata(&target).is_ok() {
        ensure!(
            read_launcher(&target)? == bytes,
            "installed UI launcher does not match its digest"
        );
        return Ok(());
    }
    let temp = tempfile::tempdir_in(&directory)?;
    let staged = temp.path().join(NAME);
    super::run_ok(
        "/usr/bin/ditto",
        &[&source.to_string_lossy(), &staged.to_string_lossy()],
    )?;
    fs::set_permissions(&staged, fs::Permissions::from_mode(0o500))?;
    if read_launcher(&staged)? != bytes {
        bail!("UI launcher changed while staging");
    }
    fs::hard_link(staged, target).context("publishing protected UI launcher")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn launcher_install_is_content_addressed_and_rejects_redirects() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let bin = root.join("Contents/MacOS");
        fs::create_dir_all(&bin).unwrap();
        let source = bin.join(NAME);
        fs::write(&source, b"launcher").unwrap();
        fs::set_permissions(&source, fs::Permissions::from_mode(0o755)).unwrap();
        install(root, root).unwrap();
        install(root, root).unwrap();
        let hash = hex::encode(Sha256::digest(b"launcher"));
        let file = root
            .join("Library/Application Support/codypendent/launchers")
            .join(hash)
            .join(NAME);
        assert_eq!(read_launcher(&file).unwrap(), b"launcher");
        fs::remove_file(&file).unwrap();
        symlink(&source, &file).unwrap();
        assert!(install(root, root).is_err());
    }
}
