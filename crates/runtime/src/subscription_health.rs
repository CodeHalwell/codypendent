//! Local subscription windows and aggregate outcomes. Never persist objectives,
//! repository names, provider responses, or a user's credentials.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    io::{self, Read},
    path::Path,
};
pub const PROVIDERS: [&str; 4] = ["codex-acp", "claude-acp", "copilot", "antigravity-acp"];
pub fn family(agent: &str) -> &str {
    if agent == "github-copilot-cli" {
        "copilot"
    } else {
        agent
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Window {
    pub remaining_percent: u8,
    pub reset_at: i64,
    pub observed_at: i64,
}
impl Window {
    pub fn fresh(&self, now: i64) -> bool {
        self.remaining_percent <= 100
            && self.reset_at > now
            && (0..900).contains(&now.saturating_sub(self.observed_at))
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Health {
    pub window: Option<Window>,
    pub context: Option<(u64, u64)>,
    pub sampled_at: i64,
    pub completed: u32,
    pub attempts: u32,
    pub seconds: u64,
}
pub fn scope(repo: &Path, objective: &str, task: &str) -> String {
    let language = objective
        .split(|c: char| !c.is_ascii_alphanumeric())
        .find_map(|s| match s.to_ascii_lowercase().as_str() {
            "rs" | "rust" | "cargo" => Some("rs"),
            "py" | "python" | "pytest" => Some("py"),
            "js" | "ts" | "jsx" | "tsx" | "typescript" | "javascript" => Some("js"),
            "swift" => Some("swift"),
            "go" | "golang" => Some("go"),
            _ => None,
        })
        .unwrap_or("general");
    hex::encode(Sha256::digest(format!(
        "{}:{task}:{language}",
        repo.display()
    )))
}
fn file(key: &str) -> String {
    format!("subscription-{}.json", hex::encode(Sha256::digest(key)))
}
pub fn read(data: &Path, key: &str) -> io::Result<Health> {
    let fd = match rustix::fs::open(
        data.join(file(key)),
        rustix::fs::OFlags::RDONLY
            | rustix::fs::OFlags::NOFOLLOW
            | rustix::fs::OFlags::NONBLOCK
            | rustix::fs::OFlags::CLOEXEC,
        rustix::fs::Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => return Ok(Health::default()),
        Err(e) => return Err(e.into()),
    };
    let f = std::fs::File::from(fd);
    if !f.metadata()?.is_file() {
        return Err(io::Error::other("Expected subscription file"));
    }
    Ok(serde_json::from_reader(f.take(8192))?)
}
pub fn record(data: &Path, key: &str, sample: Health) -> io::Result<()> {
    let dir = std::fs::File::open(data)?;
    rustix::fs::flock(&dir, rustix::fs::FlockOperation::LockExclusive)?;
    let mut old = read(data, key)?;
    if old.attempts >= 32 {
        old.attempts /= 2;
        old.completed /= 2;
        old.seconds /= 2;
    }
    old.attempts = old.attempts.saturating_add(sample.attempts);
    old.completed = old.completed.saturating_add(sample.completed);
    old.seconds = old.seconds.saturating_add(sample.seconds);
    if sample.sampled_at >= old.sampled_at {
        old.sampled_at = sample.sampled_at;
        old.context = sample.context;
    }
    if let Some(w) = sample.window {
        if old
            .window
            .as_ref()
            .is_none_or(|previous| w.observed_at >= previous.observed_at)
        {
            old.window = Some(w);
        }
    }
    let tmp = tempfile::NamedTempFile::new_in(data)?;
    serde_json::to_writer(tmp.as_file(), &old)?;
    tmp.persist(data.join(file(key)))?;
    Ok(())
}
pub fn weight(data: &Path, key: &str, now: i64) -> i8 {
    let Ok(s) = read(data, key) else { return 0 };
    if s.attempts < 4 || !(0..2592000).contains(&now.saturating_sub(s.sampled_at)) {
        return 0;
    }
    let ratio = s.completed as f64 / s.attempts as f64;
    let speed = s.seconds / u64::from(s.attempts);
    if ratio < 0.5 {
        -1
    } else if ratio >= 0.9 && speed < 180 {
        1
    } else {
        0
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn window_and_prior_decay() {
        let tmp = tempfile::tempdir().unwrap();
        let w = Window {
            observed_at: 50,
            reset_at: 100,
            remaining_percent: 0,
        };
        assert!(w.fresh(99));
        assert!(!w.fresh(100));
        assert!(!w.fresh(49));
        let key = scope(tmp.path(), "fix cargo", "repair");
        for _ in 0..4 {
            record(
                tmp.path(),
                &key,
                Health {
                    attempts: 1,
                    completed: 1,
                    sampled_at: 10,
                    ..Health::default()
                },
            )
            .unwrap();
        }
        assert_eq!(weight(tmp.path(), &key, 20), 1);
        assert_eq!(weight(tmp.path(), &key, 3000000), 0);
        assert_eq!(
            weight(tmp.path(), &scope(tmp.path(), "fix pytest", "repair"), 20),
            0
        );
    }
}
