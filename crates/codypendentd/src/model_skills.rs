//! Per-model procedures promoted or retired from observed run outcomes.
//! A single atomic Markdown record per family holds the audit trail. Only the
//! compiled procedure can enter a prompt, regardless of local file contents.

pub(crate) mod storage;

use codypendent_protocol::RunId;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fmt::Write;
use std::io;
use std::path::{Path, PathBuf};

const WINDOW: usize = 32;
const STATE_MARKER: &str = "\n<!-- codypendent-model-skill-v1\n";

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) enum SkillFamily {
    Navigation,
    Verification,
    ToolCalls,
    HumanFeedback,
}

impl SkillFamily {
    fn file(self) -> &'static str {
        match self {
            Self::Navigation => "navigation.md",
            Self::Verification => "verification.md",
            Self::ToolCalls => "tool-calls.md",
            Self::HumanFeedback => "human-feedback.md",
        }
    }

    fn procedure(self) -> &'static str {
        match self {
            Self::Navigation => include_str!("model_skills/navigation.md"),
            Self::Verification => include_str!("model_skills/verification.md"),
            Self::ToolCalls => include_str!("model_skills/tool-calls.md"),
            Self::HumanFeedback => include_str!("model_skills/human-feedback.md"),
        }
        .trim()
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SkillSignal {
    NeedsHelp,
    Clean,
    Unknown,
}

#[derive(Clone, Debug)]
pub(crate) struct ModelSkillLibrary {
    data_dir: PathBuf,
    key: String,
}

impl ModelSkillLibrary {
    pub(crate) fn new(data_dir: &Path, identity: &str) -> Self {
        Self {
            data_dir: data_dir.into(),
            key: hex::encode(Sha256::digest(identity.as_bytes())),
        }
    }

    fn history(&self, family: SkillFamily) -> io::Result<History> {
        let dir = match storage::directory(&self.data_dir, &self.key, false) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(History::default()),
            other => other?,
        };
        History::load(storage::read(&dir, family.file())?)
    }

    pub(crate) fn signals(&self, family: SkillFamily) -> io::Result<BTreeMap<RunId, SkillSignal>> {
        Ok(self.history(family)?.runs)
    }

    pub(crate) fn guidance(&self, family: SkillFamily) -> io::Result<Option<&'static str>> {
        Ok(self
            .history(family)?
            .current()
            .active
            .then(|| family.procedure()))
    }

    pub(crate) fn record(
        &self,
        run_id: RunId,
        family: SkillFamily,
        signal: SkillSignal,
    ) -> io::Result<()> {
        if signal == SkillSignal::Unknown {
            return Ok(());
        }
        let dir = storage::directory(&self.data_dir, &self.key, true)?;
        rustix::fs::flock(&dir, rustix::fs::FlockOperation::LockExclusive)?;
        let mut history = History::load(storage::read(&dir, family.file())?)?;
        if history.insert(run_id, signal) {
            storage::replace(&dir, family.file(), &history.markdown(family)?)?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
struct Status {
    active: bool,
    previous: Option<SkillSignal>,
}

impl Status {
    fn observe(&mut self, signal: SkillSignal) {
        if self.previous == Some(signal) {
            self.active = signal == SkillSignal::NeedsHelp;
        }
        self.previous = Some(signal);
    }
}

// RunIds are UUIDv7. Folding in run-start order makes concurrent completions and
// ledger replays deterministic. A watermark stops evicted evidence voting again.
#[derive(Default, Serialize, Deserialize)]
struct History {
    retired_through: Option<RunId>,
    before_window: Status,
    runs: BTreeMap<RunId, SkillSignal>,
}

impl History {
    fn load(text: Option<String>) -> io::Result<Self> {
        let Some(text) = text else {
            return Ok(Self::default());
        };
        let raw = text
            .rsplit_once(STATE_MARKER)
            .and_then(|(_, state)| state.strip_suffix("\n-->\n"))
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "invalid model skill record")
            })?;
        let history: Self = serde_json::from_str(raw)?;
        if history.runs.len() > WINDOW || history.runs.values().any(|s| *s == SkillSignal::Unknown)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid model skill evidence",
            ));
        }
        Ok(history)
    }

    fn insert(&mut self, id: RunId, signal: SkillSignal) -> bool {
        if self.retired_through.is_some_and(|oldest| id <= oldest) || self.runs.contains_key(&id) {
            return false;
        }
        self.runs.insert(id, signal);
        if self.runs.len() > WINDOW {
            let (oldest, outcome) = self.runs.pop_first().expect("window is nonempty");
            self.before_window.observe(outcome);
            self.retired_through = Some(oldest);
        }
        true
    }

    fn current(&self) -> Status {
        let mut status = self.before_window;
        for &signal in self.runs.values() {
            status.observe(signal);
        }
        status
    }

    fn markdown(&self, family: SkillFamily) -> io::Result<String> {
        let active = if self.current().active {
            "active"
        } else {
            "inactive"
        };
        let failures = self
            .runs
            .values()
            .filter(|s| **s == SkillSignal::NeedsHelp)
            .count();
        let clean = self.runs.len() - failures;
        let title = family.file().trim_end_matches(".md").replace('-', " ");
        let mut text = format!("# Model skill for {title}\n\nStatus: {active}\n\n{}\n\n## Recorded outcomes\n\nThe recent window contains {failures} needing help and {clean} clean. Two consecutive matching outcomes activate or retire the procedure.\n\n",family.procedure());
        for (run, signal) in self.runs.iter().rev() {
            let label = if *signal == SkillSignal::NeedsHelp {
                "needs help"
            } else {
                "clean"
            };
            writeln!(text, "- `{run}` {label}").expect("writing to string");
        }
        text.push_str(STATE_MARKER);
        text.push_str(&serde_json::to_string(self)?);
        text.push_str("\n-->\n");
        Ok(text)
    }
}

#[cfg(test)]
mod tests;
