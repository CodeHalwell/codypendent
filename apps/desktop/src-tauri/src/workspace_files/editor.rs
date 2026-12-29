use super::{read, regular_file, validate, PREVIEW_BYTES};
use anyhow::{ensure, Result};
use std::fs::{File, Permissions};
use std::io::Write;
use std::path::Path;

fn check(root: &Path, path: &str, expected: &str) -> Result<()> {
    let current = read(root, path)?;
    ensure!(
        !current.truncated && current.text == expected,
        "This file changed on disk. Copy your edits and reload before saving. ({path})"
    );
    Ok(())
}

pub(super) fn save(root: &Path, path: &str, expected: &str, text: &str) -> Result<()> {
    validate(path)?;
    ensure!(
        text.len() <= PREVIEW_BYTES as usize && !text.contains('\0'),
        "Only UTF-8 text up to 512 KB can be saved."
    );
    let permissions = regular_file(root, path)?.metadata()?.permissions();
    ensure!(!permissions.readonly(), "This file is read-only.");
    replace(root, path, |file| {
        write_contents(file, text, permissions)?;
        check(root, path, expected)
    })
}

fn write_contents(file: &mut File, text: &str, permissions: Permissions) -> Result<()> {
    file.write_all(text.as_bytes())?;
    #[cfg(unix)]
    let permissions = {
        use std::os::unix::fs::PermissionsExt;
        Permissions::from_mode(permissions.mode() & 0o777)
    };
    file.set_permissions(permissions)?;
    file.sync_all()?;
    Ok(())
}

// The directory handle pins every operation, including cleanup and the final rename.
// A replacement symlink in the directory chain cannot redirect a write elsewhere.
#[cfg(unix)]
fn replace(root: &Path, path: &str, write: impl FnOnce(&mut File) -> Result<()>) -> Result<()> {
    use rustix::fs::{openat, renameat, unlinkat, AtFlags, Mode, OFlags};
    let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
    let dir = super::open(root, parent, true)?;
    let tmp = format!(".cody-{}.tmp", codypendent_protocol::SessionId::new());
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC;
    let mut file = File::from(openat(&dir, tmp.as_str(), flags, Mode::RUSR | Mode::WUSR)?);
    let result = write(&mut file).and_then(|()| {
        renameat(&dir, tmp.as_str(), &dir, name)?;
        Ok(())
    });
    if result.is_err() {
        let _ = unlinkat(&dir, tmp.as_str(), AtFlags::empty());
    }
    result
}

#[cfg(not(unix))]
fn replace(root: &Path, path: &str, write: impl FnOnce(&mut File) -> Result<()>) -> Result<()> {
    use anyhow::Context;
    let target = super::checked_path(root, path)?;
    let mut file = tempfile::NamedTempFile::new_in(target.parent().context("Invalid file path")?)?;
    write(file.as_file_mut())?;
    file.persist(target)?;
    Ok(())
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Edit {
    pub path: String,
    pub expected: String,
    pub text: String,
}

fn preflight(root: &Path, edits: &[Edit]) -> Result<()> {
    ensure!((1..=256).contains(&edits.len()), "Choose 1 to 256 files.");
    let mut names = std::collections::HashSet::new();
    let mut bytes = 0;
    for edit in edits {
        bytes += edit.expected.len() + edit.text.len();
        ensure!(
            bytes <= 32 * 1024 * 1024,
            "Select a smaller batch of files."
        );
        let key = if cfg!(any(target_os = "macos", windows)) {
            edit.path.to_lowercase()
        } else {
            edit.path.clone()
        };
        ensure!(names.insert(key), "Duplicate edit for {}", edit.path);
        ensure!(
            edit.text.len() <= PREVIEW_BYTES as usize && !edit.text.contains('\0'),
            "Edit exceeds the text limit in {}",
            edit.path
        );
        check(root, &edit.path, &edit.expected)?;
        ensure!(
            !regular_file(root, &edit.path)?
                .metadata()?
                .permissions()
                .readonly(),
            "{} is read-only.",
            edit.path
        );
    }
    Ok(())
}

pub(super) fn save_batch(root: &Path, edits: &[Edit]) -> Result<()> {
    preflight(root, edits)?;
    for (index, edit) in edits.iter().enumerate() {
        if let Err(error) = save(root, &edit.path, &edit.expected, &edit.text) {
            let failed: Vec<&str> = edits[..index]
                .iter()
                .rev()
                .filter(|e| save(root, &e.path, &e.text, &e.expected).is_err())
                .map(|e| e.path.as_str())
                .collect();
            ensure!(
                failed.is_empty(),
                "{error}. Check these files manually, rollback failed for {}",
                failed.join(", ")
            );
            return Err(error);
        }
    }
    Ok(())
}
