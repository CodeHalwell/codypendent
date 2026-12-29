//! Copilot can report an exhausted subscription as a successful ACP end_turn.
//! Treat availability separately from model quality. Never replay a turn here:
//! an adapter may already have changed a file or performed an external action.
use crate::model_skills::storage;
use sha2::{Digest, Sha256};
use std::{io, path::Path};

pub(crate) const CODE: &str = "acp.copilot-quota";
const FILE: &str = "quota-at";
const RETRY_AFTER: i64 = 15 * 60;

// This record is scoped to the daemon's data profile. It contains no credential,
// request ID, prompt, quality signal or model instruction.
fn directory(data: &Path, create: bool) -> io::Result<std::fs::File> {
    let key = hex::encode(Sha256::digest(b"subscription-availability-v1:copilot"));
    storage::directory(data, &key, create)
}

pub(crate) fn record(data: &Path, now: i64) -> io::Result<()> {
    let dir = directory(data, true)?;
    rustix::fs::flock(&dir, rustix::fs::FlockOperation::LockExclusive)?;
    storage::replace(&dir, FILE, &now.to_string())
}

pub(super) fn active(data: &Path, now: i64) -> bool {
    match directory(data, false).and_then(|dir| storage::read(&dir, FILE)) {
        Ok(Some(raw)) => raw
            .parse::<i64>()
            .is_ok_and(|at| (0..RETRY_AFTER).contains(&now.saturating_sub(at))),
        Ok(None) => false,
        Err(e) if e.kind() == io::ErrorKind::NotFound => false,
        Err(error) => {
            tracing::warn!(%error, "could not read Copilot availability");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quota_expires_without_crossing_profiles_or_trusting_future_timestamps() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        assert!(!active(a.path(), 100));
        record(a.path(), 100).unwrap();
        assert!(active(a.path(), 100));
        assert!(!active(b.path(), 100));
        assert!(active(a.path(), 100 + RETRY_AFTER - 1));
        assert!(!active(a.path(), 100 + RETRY_AFTER));
        assert!(!active(a.path(), 99));
    }
}
