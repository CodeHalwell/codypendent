use super::BrowserInput;
use codypendent_protocol::SessionId;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

const LIMIT: usize = 1_500_000;
const TTL: Duration = Duration::from_secs(600);
const UNAVAILABLE: &str = "The baseline expired, was already used or belongs to another page or chat. Request a new screenshot.";
static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(super) fn valid(key: &str) -> bool {
    key.len() == 32
        && key
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn image(bytes: &[u8]) -> bool {
    bytes.len() <= LIMIT && bytes.starts_with(&[0xff, 0xd8, 0xff]) && bytes.ends_with(&[0xff, 0xd9])
}

fn directory(data: &Path) -> Result<PathBuf, String> {
    let dir = data.join("browser-baselines");
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    match builder.create(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(_) => return Err(UNAVAILABLE.into()),
    }
    let meta = dir.symlink_metadata().map_err(|_| UNAVAILABLE)?;
    if !meta.is_dir() {
        return Err(UNAVAILABLE.into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.uid() != rustix::process::getuid().as_raw() || meta.mode() & 0o077 != 0 {
            return Err(UNAVAILABLE.into());
        }
    }
    Ok(dir)
}

fn location(dir: &Path, session: SessionId, url: &str, key: &str) -> Result<PathBuf, String> {
    if !valid(key) {
        return Err(UNAVAILABLE.into());
    }
    let url = reqwest::Url::parse(url).map_err(|_| UNAVAILABLE)?;
    let digest = Sha256::new()
        .chain_update(session.to_string())
        .chain_update(key)
        .chain_update(url.as_str())
        .finalize();
    Ok(dir.join(hex::encode(digest)))
}

fn fresh(meta: &fs::Metadata) -> bool {
    meta.is_file()
        && meta.len() <= LIMIT as u64
        && meta
            .modified()
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age < TTL)
}

fn available(dir: &Path) -> Result<(), String> {
    let mut count = 0;
    for entry in fs::read_dir(dir).map_err(|_| UNAVAILABLE)?.take(64) {
        let path = entry.map_err(|_| UNAVAILABLE)?.path();
        if path.symlink_metadata().is_ok_and(|m| fresh(&m)) {
            count += 1;
        } else {
            let _ = fs::remove_file(&path);
        }
    }
    if count >= 8 {
        return Err("Eight screenshots are waiting. Use one or wait ten minutes.".into());
    }
    Ok(())
}

pub fn attach_baseline(
    data: &Path,
    session: SessionId,
    url: &str,
    bytes: &[u8],
) -> Result<String, String> {
    BrowserInput {
        url: url.into(),
        steps: vec![],
        screenshot: true,
        baseline: None,
        viewport: None,
    }
    .validate()?;
    if !image(bytes) {
        return Err("Expected a JPEG screenshot up to 1.5 MB.".into());
    }
    let _guard = LOCK.lock().map_err(|_| UNAVAILABLE)?;
    let dir = directory(data)?;
    available(&dir)?;
    let key = hex::encode(Sha256::digest(format!(
        "{}{}",
        uuid::Uuid::now_v7(),
        uuid::Uuid::now_v7()
    )))[..32]
        .to_owned();
    let path = location(&dir, session, url, &key)?;
    let mut file = tempfile::NamedTempFile::new_in(&dir).map_err(|_| UNAVAILABLE)?;
    file.write_all(bytes).map_err(|_| UNAVAILABLE)?;
    file.into_temp_path()
        .persist_noclobber(&path)
        .map_err(|_| UNAVAILABLE)?;
    let path = tempfile::TempPath::try_from_path(path).map_err(|_| UNAVAILABLE)?;
    tokio::spawn(async move {
        tokio::time::sleep(TTL).await;
        drop(path);
    });
    Ok(key)
}

pub(super) fn take(
    data: &Path,
    session: SessionId,
    url: &str,
    key: &str,
) -> Result<Vec<u8>, String> {
    let path = location(&directory(data)?, session, url, key)?;
    let meta = path.symlink_metadata().map_err(|_| UNAVAILABLE)?;
    if !fresh(&meta) {
        return Err(UNAVAILABLE.into());
    }
    let mut bytes = Vec::new();
    fs::File::open(&path)
        .map_err(|_| UNAVAILABLE)?
        .take(LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| UNAVAILABLE)?;
    fs::remove_file(path).map_err(|_| UNAVAILABLE)?;
    if !image(&bytes) {
        return Err(UNAVAILABLE.into());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn exact_image_is_single_use_and_scoped() {
        let dir = tempfile::tempdir().unwrap();
        let session = SessionId::new();
        let url = "http://localhost:5173/home";
        let jpeg = &[255, 216, 255, 224, 255, 217];
        let token = attach_baseline(dir.path(), session, url, jpeg).unwrap();
        assert!(take(dir.path(), SessionId::new(), url, &token).is_err());
        assert!(take(dir.path(), session, "http://localhost:5173/other", &token).is_err());
        assert_eq!(take(dir.path(), session, url, &token).unwrap(), jpeg);
        assert!(take(dir.path(), session, url, &token).is_err());
        assert!(attach_baseline(dir.path(), session, "https://example.org", jpeg).is_err());
        assert!(attach_baseline(dir.path(), session, url, &[0; 32]).is_err());
    }
}
