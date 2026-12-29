use super::{Digest, File, Sha256};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct DiskCache(PathBuf);

fn private(path: &Path) -> io::Result<()> {
    let meta = path.symlink_metadata()?;
    if !meta.is_dir() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o077 != 0 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
    }
    Ok(())
}

fn directory(path: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    match builder.create(path) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    private(path)
}

impl DiskCache {
    pub fn open(data: &Path, root: &Path) -> io::Result<Self> {
        let data = data.canonicalize()?;
        let root = root.canonicalize()?;
        if data.starts_with(&root) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let base = data.join("discovery-v1");
        directory(&base)?;
        let name = Sha256::digest(root.as_os_str().as_encoded_bytes());
        let cache = base.join(hex::encode(name));
        directory(&cache)?;
        Ok(Self(cache))
    }

    pub fn clear(self) -> io::Result<()> {
        self.check()?;
        fs::remove_dir_all(self.0)
    }

    fn check(&self) -> io::Result<()> {
        private(self.0.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
        private(&self.0)
    }

    fn path(&self, path: &str, kind: &str) -> PathBuf {
        self.0
            .join(format!("{}.{}", hex::encode(Sha256::digest(path)), kind))
    }

    pub(super) fn header(
        &self,
        path: &str,
        kind: &str,
        key: &[u8; 32],
    ) -> Option<(fs::File, [u8; 64])> {
        self.check().ok()?;
        let path = self.path(path, kind);
        let meta = path.symlink_metadata().ok()?;
        if !meta.is_file() || !(64..=8_388_608).contains(&meta.len()) {
            return None;
        }
        let mut file = fs::File::open(path).ok()?;
        let mut header = [0; 64];
        file.read_exact(&mut header).ok()?;
        if header[..32] != key[..] {
            return None;
        }
        Some((file, header))
    }

    pub(super) fn load(&self, path: &str, kind: &str, key: &[u8; 32]) -> Option<Vec<u8>> {
        let (file, header) = self.header(path, kind, key)?;
        let mut bytes = Vec::new();
        file.take(8_388_609).read_to_end(&mut bytes).ok()?;
        (Sha256::digest(&bytes)[..] == header[32..]).then_some(bytes)
    }

    pub(super) fn save(
        &self,
        path: &str,
        kind: &str,
        key: &[u8; 32],
        bytes: &[u8],
    ) -> io::Result<()> {
        self.check()?;
        if bytes.len() > 8_388_608 - 64 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut tmp = tempfile::NamedTempFile::new_in(&self.0)?;
        tmp.write_all(key)?;
        tmp.write_all(&Sha256::digest(bytes))?;
        tmp.write_all(bytes)?;
        tmp.persist(self.path(path, kind))?;
        Ok(())
    }

    pub(super) fn restore(&self, path: &str, digest: &[u8; 32], source: &str) -> Option<File> {
        let data = self.load(path, "parse", digest)?;
        let mut file: File = serde_json::from_slice(&data).ok()?;
        if file.declarations.is_empty()
            || file
                .declarations
                .iter()
                .any(|d| d.site.path != path || d.site.line == 0)
        {
            return None;
        }
        super::populate(&mut file.declarations, source)?;
        Some(file)
    }
}
