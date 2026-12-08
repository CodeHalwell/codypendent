//! Integrity checks for bounded reads from one already-open artifact descriptor.

use std::collections::VecDeque;
use std::os::unix::fs::MetadataExt;

use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::sync::Mutex;

use codypendent_runtime::tools::MAX_PAGE_BYTES;

pub(super) const MAX_VERIFIED_ARTIFACT_BYTES: u64 = 16 * 1024 * 1024;
const VERIFY_BUFFER_BYTES: usize = 64 * 1024;
const VERIFIED_CACHE_ENTRIES: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Fingerprint {
    device: u64,
    inode: u64,
    length: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl Fingerprint {
    async fn read(file: &tokio::fs::File) -> anyhow::Result<Self> {
        let metadata = file.metadata().await?;
        anyhow::ensure!(metadata.is_file(), "artifact blob is not a regular file");
        Ok(Self {
            device: metadata.dev(),
            inode: metadata.ino(),
            length: metadata.len(),
            modified: (metadata.mtime(), metadata.mtime_nsec()),
            changed: (metadata.ctime(), metadata.ctime_nsec()),
        })
    }
}

struct VerifiedBlob {
    sha256: String,
    fingerprint: Fingerprint,
    verification_bytes: u64,
}

impl VerifiedBlob {
    async fn page(
        &self,
        file: &mut tokio::fs::File,
        offset: u64,
        max_bytes: usize,
    ) -> anyhow::Result<Vec<u8>> {
        anyhow::ensure!(
            (1..=MAX_PAGE_BYTES).contains(&max_bytes),
            "invalid artifact byte budget"
        );
        let remaining = self
            .fingerprint
            .length
            .checked_sub(offset)
            .ok_or_else(|| anyhow::anyhow!("artifact offset exceeds stored byte length"))?;
        file.seek(std::io::SeekFrom::Start(offset)).await?;
        let mut bytes = vec![0; remaining.min((max_bytes + 3) as u64) as usize];
        file.read_exact(&mut bytes).await?;
        anyhow::ensure!(
            Fingerprint::read(file).await? == self.fingerprint,
            "artifact changed while reading its verified page"
        );
        Ok(bytes)
    }
}

#[derive(Default)]
pub(super) struct ArtifactIntegrity {
    verified: Mutex<VecDeque<(String, Fingerprint)>>,
}

impl ArtifactIntegrity {
    pub(super) async fn read_page(
        &self,
        file: &mut tokio::fs::File,
        sha256: &str,
        length: u64,
        offset: u64,
        max_bytes: usize,
    ) -> anyhow::Result<(Vec<u8>, u64)> {
        let verified = self.verify(file, sha256, length).await?;
        let bytes = verified.page(file, offset, max_bytes).await?;
        let mut cache = self.verified.lock().await;
        cache.retain(|(sha, fingerprint)| sha != sha256 || *fingerprint != verified.fingerprint);
        cache.push_back((verified.sha256, verified.fingerprint));
        if cache.len() > VERIFIED_CACHE_ENTRIES {
            cache.pop_front();
        }
        Ok((bytes, verified.verification_bytes))
    }

    async fn verify(
        &self,
        file: &mut tokio::fs::File,
        sha256: &str,
        length: u64,
    ) -> anyhow::Result<VerifiedBlob> {
        anyhow::ensure!(
            length <= MAX_VERIFIED_ARTIFACT_BYTES,
            "artifact exceeds the 16 MiB integrity-verification limit"
        );
        let before = Fingerprint::read(file).await?;
        anyhow::ensure!(
            before.length == length,
            "artifact stored byte length does not match its blob"
        );
        let cached = self
            .verified
            .lock()
            .await
            .iter()
            .any(|(sha, fingerprint)| sha == sha256 && *fingerprint == before);
        if !cached {
            let actual = hash_descriptor(file, length).await?;
            anyhow::ensure!(
                Fingerprint::read(file).await? == before,
                "artifact changed during integrity verification"
            );
            anyhow::ensure!(actual == sha256, "artifact integrity verification failed");
        }
        Ok(VerifiedBlob {
            sha256: sha256.to_owned(),
            fingerprint: before,
            verification_bytes: if cached { 0 } else { length },
        })
    }
}

async fn hash_descriptor(file: &mut tokio::fs::File, length: u64) -> anyhow::Result<String> {
    file.seek(std::io::SeekFrom::Start(0)).await?;
    let mut digest = Sha256::new();
    let mut buffer = vec![0; VERIFY_BUFFER_BYTES];
    let mut remaining = length;
    while remaining > 0 {
        let limit = remaining.min(buffer.len() as u64) as usize;
        let read = file.read(&mut buffer[..limit]).await?;
        anyhow::ensure!(read > 0, "artifact ended during integrity verification");
        digest.update(&buffer[..read]);
        remaining -= read as u64;
    }
    Ok(hex::encode(digest.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn fixture(
        bytes: &[u8],
    ) -> (
        tempfile::TempDir,
        std::path::PathBuf,
        String,
        tokio::fs::File,
    ) {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("blob");
        std::fs::write(&path, bytes).unwrap();
        let digest = hex::encode(Sha256::digest(bytes));
        let file = tokio::fs::File::open(&path).await.unwrap();
        (directory, path, digest, file)
    }

    #[tokio::test]
    async fn first_page_hashes_once_and_unchanged_pages_only_read_requested_bytes() {
        let bytes = [vec![b'a'; 243_000], b"MIDDLE".to_vec(), vec![b'z'; 243_000]].concat();
        let (_directory, path, digest, mut file) = fixture(&bytes).await;
        let integrity = ArtifactIntegrity::default();
        let (first, hashed) = integrity
            .read_page(&mut file, &digest, bytes.len() as u64, 243_000, 512)
            .await
            .unwrap();
        assert!(first.starts_with(b"MIDDLE"));
        assert_eq!((first.len(), hashed), (515, 486_006));
        let mut file = tokio::fs::File::open(&path).await.unwrap();
        let (second, hashed_again) = integrity
            .read_page(&mut file, &digest, bytes.len() as u64, 243_512, 512)
            .await
            .unwrap();
        assert_eq!((second.len(), hashed_again), (515, 0));
        eprintln!(
            "verified artifact: first_read={} cached_read={}",
            hashed + first.len() as u64,
            second.len()
        );
    }

    #[tokio::test]
    async fn same_size_corruption_is_rejected_before_and_after_a_cache_hit() {
        let (_directory, path, digest, mut file) = fixture(b"original").await;
        let integrity = ArtifactIntegrity::default();
        integrity
            .read_page(&mut file, &digest, 8, 0, 4)
            .await
            .unwrap();
        std::fs::write(&path, b"tampered").unwrap();
        assert!(integrity
            .read_page(&mut file, &digest, 8, 0, 4)
            .await
            .unwrap_err()
            .to_string()
            .contains("integrity"));
        let other = ArtifactIntegrity::default();
        assert!(other
            .read_page(&mut file, &digest, 8, 0, 4)
            .await
            .unwrap_err()
            .to_string()
            .contains("integrity"));
    }

    #[tokio::test]
    async fn a_change_after_verification_never_returns_a_page() {
        let (_directory, path, digest, mut file) = fixture(b"original").await;
        let integrity = ArtifactIntegrity::default();
        let verified = integrity.verify(&mut file, &digest, 8).await.unwrap();
        std::fs::write(&path, b"tampered").unwrap();
        let error = verified.page(&mut file, 0, 4).await.unwrap_err();
        assert!(error.to_string().contains("changed while reading"));
        assert!(integrity.verified.lock().await.is_empty());
    }

    #[tokio::test]
    async fn oversized_blobs_are_refused_even_with_a_matching_cache_entry() {
        let (_directory, path, digest, mut file) = fixture(b"").await;
        std::fs::OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap()
            .set_len(MAX_VERIFIED_ARTIFACT_BYTES + 1)
            .unwrap();
        let fingerprint = Fingerprint::read(&file).await.unwrap();
        let integrity = ArtifactIntegrity::default();
        integrity
            .verified
            .lock()
            .await
            .push_back((digest.clone(), fingerprint));
        let error = integrity
            .read_page(&mut file, &digest, fingerprint.length, 0, 4)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("16 MiB"));
    }
}
