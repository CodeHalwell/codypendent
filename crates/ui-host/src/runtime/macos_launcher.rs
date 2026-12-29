use std::fs::File;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::{checksum_of, trusted_launcher_file, RESOURCE_LAUNCHER};

const PRIVATE_ROOT: &str = "Library/Application Support/codypendent/launchers";
const MAX_BYTES: u64 = 16 * 1024 * 1024;

fn digest(path: &Path) -> Option<String> {
    let file = File::open(path).ok()?;
    let metadata = file.metadata().ok()?;
    let host = std::env::current_exe().ok()?.metadata().ok()?;
    if !metadata.is_file()
        || !(1..=MAX_BYTES).contains(&metadata.len())
        || metadata.mode() & 0o111 == 0
        || metadata.mode() & 0o022 != 0
        || (metadata.uid() != 0 && metadata.uid() != host.uid())
    {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 != metadata.len() {
        return None;
    }
    checksum_of(&bytes)
        .strip_prefix("sha256:")
        .map(str::to_owned)
}

pub(super) fn verified(path: &Path) -> bool {
    if path.canonicalize().ok().as_deref() != Some(path) || !trusted_launcher_file(path) {
        return false;
    }
    let Some(parent) = path.parent() else {
        return false;
    };
    if parent
        .parent()
        .is_some_and(|root| root.ends_with(PRIVATE_ROOT))
    {
        return parent
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|expected| digest(path).as_deref() == Some(expected));
    }
    true
}

pub(super) fn resolve(bin: &Path, home: Option<&Path>) -> Option<PathBuf> {
    let bundled = bin.join(RESOURCE_LAUNCHER);
    if bundled.canonicalize().ok()? != bundled || !bundled.is_file() {
        return None;
    }
    if trusted_launcher_file(&bundled) {
        return Some(bundled);
    }
    // The bundle can identify an installer-provisioned copy, never create one.
    let private = home?
        .join(PRIVATE_ROOT)
        .join(digest(&bundled)?)
        .join(RESOURCE_LAUNCHER);
    verified(&private).then_some(private)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::{symlink, PermissionsExt};

    fn mode(path: &Path, bits: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(bits)).unwrap();
    }

    fn executable(path: &Path, bytes: &[u8]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
        mode(path, 0o700);
    }

    struct Bundle {
        home: tempfile::TempDir,
        bin: PathBuf,
        private: PathBuf,
    }

    impl Bundle {
        fn new() -> Self {
            let home = tempfile::tempdir_in(std::env::home_dir().unwrap()).unwrap();
            let apps = home.path().join("Applications");
            let bin = apps.join("Codypendent.app/Contents/MacOS");
            let source = bin.join(RESOURCE_LAUNCHER);
            executable(&source, b"launcher");
            mode(&apps, 0o775);
            let private = home
                .path()
                .join(PRIVATE_ROOT)
                .join(digest(&source).unwrap())
                .join(RESOURCE_LAUNCHER);
            Self { home, bin, private }
        }

        fn locate(&self) -> Option<PathBuf> {
            resolve(&self.bin, Some(self.home.path()))
        }
    }

    #[test]
    fn a_protected_bundle_can_use_its_sibling_without_a_home_directory() {
        let bundle = Bundle::new();
        mode(&bundle.home.path().join("Applications"), 0o755);
        assert_eq!(
            resolve(&bundle.bin, None),
            Some(bundle.bin.join(RESOURCE_LAUNCHER))
        );
    }

    #[test]
    fn a_writable_ancestor_requires_an_existing_copy_of_the_exact_release() {
        let bundle = Bundle::new();
        assert_eq!(bundle.locate(), None);
        assert!(!bundle.private.exists());
        executable(&bundle.private, b"launcher");
        assert_eq!(bundle.locate().as_ref(), Some(&bundle.private));
        executable(&bundle.bin.join(RESOURCE_LAUNCHER), b"new release");
        assert_eq!(bundle.locate(), None);
    }

    #[test]
    fn replacing_a_private_launcher_is_detected_before_spawn() {
        let bundle = Bundle::new();
        executable(&bundle.private, b"launcher");
        let selected = bundle.locate().unwrap();
        executable(&selected, b"tampered");
        assert!(!verified(&selected));
        assert_eq!(bundle.locate(), None);
    }

    #[test]
    fn both_executables_and_the_whole_private_path_must_be_protected() {
        let bundle = Bundle::new();
        executable(&bundle.private, b"launcher");
        for target in [
            bundle.bin.join(RESOURCE_LAUNCHER),
            bundle.private.clone(),
            bundle.home.path().join("Library"),
        ] {
            mode(&target, 0o775);
            assert_eq!(bundle.locate(), None);
            mode(&target, 0o700);
        }
        mode(&bundle.private, 0o600);
        assert_eq!(bundle.locate(), None);
    }

    #[test]
    fn symlinks_never_substitute_for_the_installed_copy_or_bundle_sibling() {
        let bundle = Bundle::new();
        let other = bundle.home.path().join("alternative");
        executable(&other, b"launcher");
        fs::create_dir_all(bundle.private.parent().unwrap()).unwrap();
        symlink(&other, &bundle.private).unwrap();
        assert_eq!(bundle.locate(), None);
        fs::remove_file(&bundle.private).unwrap();
        executable(&bundle.private, b"launcher");
        let source = bundle.bin.join(RESOURCE_LAUNCHER);
        fs::remove_file(&source).unwrap();
        symlink(other, source).unwrap();
        assert_eq!(bundle.locate(), None);
    }
}
