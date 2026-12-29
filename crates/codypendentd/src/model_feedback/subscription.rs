use crate::hosted_difficulty::classify_difficulty;
use crate::model_skills::{ModelSkillLibrary, SkillFamily, SkillSignal};
use agent_framework_learning::{LearningStore, Outcome, Rating, SignalKey, Verification, View};
use agent_framework_router::{CandidateId, Score, TaskKey};
use codypendent_integrations::acp_registry::{
    agent_id_from_coordinate, agent_model_from_coordinate,
};
use codypendent_protocol::{Actor, AgentMode, EventBody, RunId, RunState, SessionId};
use codypendent_runtime::models::ModelRegistry;
use sqlx::SqlitePool;
use std::collections::HashMap;
use std::path::Path;

type ToolRecord = (String, String, Option<String>, Option<String>);

pub(crate) struct SubscriptionLearning {
    library: ModelSkillLibrary,
    prompt: &'static str,
}

fn procedure(agent: &str, model: &str) -> &'static str {
    match (agent, model) {
        (_, id) if id.ends_with("-astra") || id.contains("opus") =>
            "Trace callers only as far as needed to establish the contract. Keep the patch scoped to that contract and verify an edge case before reporting.",
        ("codex-acp", _) =>
            "Use a focused patch in the assigned checkout. Inspect the resulting diff for unrelated files. Prefer one direct check over delegating a small task.",
        ("claude-acp", _) =>
            "Read the implementation and its closest test before editing. Use the Edit tool for changes. Keep shell commands separate from edits and check the final saved file.",
        ("gemini" | "antigravity-acp", _) =>
            "Resolve workspace paths relative to the assigned checkout. Inspect tool results before retrying an edit. Verify that the intended files changed.",
        ("copilot", _) =>
            "Inspect the project test command and the matching implementation. Keep changes within the requested files and review the diff.",
        _ => "",
    }
}

impl SubscriptionLearning {
    pub(crate) fn new(data_dir: &Path, coordinate: &str, task: &str) -> Self {
        let agent = agent_id_from_coordinate(coordinate);
        let model = agent_model_from_coordinate(coordinate).unwrap_or_default();
        Self::for_route(data_dir, &CandidateId::new(agent, model), task)
    }

    fn for_route(data_dir: &Path, route: &CandidateId, task: &str) -> Self {
        let key = serde_json::json!(["acp", route.provider, route.model, task]).to_string();
        Self {
            library: ModelSkillLibrary::new(data_dir, &key),
            prompt: procedure(&route.provider, &route.model),
        }
    }

    pub(crate) fn guidance(&self, mode: AgentMode) -> String {
        let mut lines = Vec::new();
        if mode == AgentMode::Build && !self.prompt.is_empty() {
            lines.push(self.prompt);
            lines.push("Run requested tests as a separate command after the final edit. Report any blocked or failed checks accurately.");
        }
        for family in [
            SkillFamily::Verification,
            SkillFamily::ToolCalls,
            SkillFamily::HumanFeedback,
        ] {
            if family == SkillFamily::Verification && mode != AgentMode::Build {
                continue;
            }
            match self.library.guidance(family) {
                Ok(Some(text)) => lines.push(text),
                Ok(None) => {}
                Err(error) => tracing::warn!(%error, "could not read subscription guidance"),
            }
        }
        lines.join("\n")
    }

    pub(crate) async fn observe(
        self,
        evidence: Evidence,
        run: RunId,
        state: RunState,
    ) -> anyhow::Result<()> {
        if state != RunState::Completed {
            return Ok(());
        }
        tokio::task::spawn_blocking(move || evidence.record(&self.library, run)).await??;
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Edit,
    Suite,
    Other,
}

pub(crate) fn requested_suite(objective: &str, command: &[String]) -> bool {
    let suite = command.join(" ");
    if action(&format!("Terminal · {suite}")) != Action::Suite {
        return false;
    }
    let text = objective.replace('`', "");
    text.split(['!', '?', '\n'])
        .flat_map(|line| line.split(". "))
        .any(|sentence| {
            let Some((verb, rest)) = sentence.trim().split_once(' ') else {
                return false;
            };
            if !verb.eq_ignore_ascii_case("run") {
                return false;
            }
            let Some(suffix) = rest.strip_prefix(&suite) else {
                return false;
            };
            matches!(suffix, "" | ".")
                || [" after ", " as ", " and ", " then ", ","]
                    .iter()
                    .any(|s| suffix.starts_with(s))
        })
}

fn action(label: &str) -> Action {
    match label.split_once(" · ") {
        Some(("Edit File" | "Delete", _)) => Action::Edit,
        Some((
            "Terminal",
            "python3 -B -m unittest -v"
            | "python3 -m unittest"
            | "python -m unittest"
            | "python3 -m pytest"
            | "pytest"
            | "uv run pytest"
            | "cargo test"
            | "cargo test --locked"
            | "npm test"
            | "pnpm test"
            | "go test ./..."
            | "dotnet test",
        )) => Action::Suite,
        _ => Action::Other,
    }
}

fn inspection(command: &str) -> bool {
    let mut words = command.split_whitespace();
    matches!(
        (words.next(), words.next()),
        (Some("git"), Some("diff" | "status"))
    ) && command
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || " -_./".contains(c))
}

#[derive(Default)]
pub(crate) struct Evidence {
    pending: HashMap<String, Action>,
    edited: bool,
    suite: Option<String>,
    check: Option<SkillSignal>,
    completed_tools: usize,
    failed_tools: usize,
}

impl Evidence {
    pub(crate) async fn read(
        pool: &SqlitePool,
        session: SessionId,
        run: RunId,
    ) -> anyhow::Result<Self> {
        let rows: Vec<ToolRecord> = sqlx::query_as(
            "SELECT json_extract(body, '$.type'), json_extract(body, '$.tool'), json_extract(body, '$.label'), json_extract(body, '$.outcome.type')
             FROM events WHERE session_id = ? AND json_extract(body, '$.run_id') = ?
             AND json_extract(body, '$.type') IN ('ToolStarted', 'ToolUpdated', 'ToolCompleted')
             AND json_extract(body, '$.tool') LIKE 'acp:%'
             AND json_extract(actor, '$.type') = 'Agent'
             AND json_extract(actor, '$.run_id') = json_extract(body, '$.run_id')
             ORDER BY sequence DESC LIMIT 256"
        ).bind(session.to_string()).bind(run.to_string()).fetch_all(pool).await?;
        let mut evidence = Evidence::default();
        for (kind, tool, label, outcome) in rows.iter().rev() {
            evidence.observe(kind, tool, label.as_deref(), outcome.as_deref());
        }
        Ok(evidence)
    }

    pub(crate) fn set_check(&mut self, result: Option<bool>) {
        self.check = result.map(|passed| {
            if passed {
                SkillSignal::Clean
            } else {
                SkillSignal::NeedsHelp
            }
        });
    }

    // An adapter's reported status is a weak routing signal, never a verification receipt.
    fn observe(&mut self, kind: &str, tool: &str, label: Option<&str>, outcome: Option<&str>) {
        if !tool.starts_with("acp:") || tool == "acp:" {
            return;
        }
        if kind == "ToolCompleted" {
            self.complete(tool, outcome);
            return;
        }
        let label = label.unwrap_or_default();
        if kind == "ToolUpdated" {
            // Claude finishes edits with a generic path-only update on the same call.
            if !self.pending.contains_key(tool) || label == "Tool" || label.starts_with("Tool · ")
            {
                return;
            }
        }
        let role = action(label);
        if let Some(command) = label.strip_prefix("Terminal · ") {
            if role != Action::Suite && !inspection(command) {
                self.check = None;
                self.suite = None;
            }
        }
        self.pending.insert(tool.into(), role);
        match role {
            Action::Edit => self.edit(false),
            Action::Suite if self.edited => {
                self.suite = Some(tool.into());
                self.check = None;
            }
            _ => {}
        }
    }

    fn edit(&mut self, completed: bool) {
        self.edited = completed;
        self.check = None;
        self.suite = None;
    }

    fn complete(&mut self, tool: &str, outcome: Option<&str>) {
        let Some(role) = self.pending.remove(tool) else {
            return;
        };
        let success = match outcome {
            Some("Succeeded") => true,
            Some("Failed") => false,
            _ => return,
        };
        if role == Action::Suite {
            if self.suite.as_deref() == Some(tool) {
                self.check = Some(if success {
                    SkillSignal::Clean
                } else {
                    SkillSignal::NeedsHelp
                });
            }
            return;
        }
        if role == Action::Edit {
            self.edit(success);
        }
        if success {
            self.completed_tools += 1;
        } else {
            self.failed_tools += 1;
        }
    }

    fn record(self, library: &ModelSkillLibrary, run: RunId) -> std::io::Result<()> {
        if let Some(signal) = self.check {
            library.record(run, SkillFamily::Verification, signal)?;
        }
        let signal = match (self.completed_tools, self.failed_tools) {
            (_, 2..) => SkillSignal::NeedsHelp,
            (1.., 0) => SkillSignal::Clean,
            _ => SkillSignal::Unknown,
        };
        library.record(run, SkillFamily::ToolCalls, signal)
    }
}

// Replay only the two bounded, validated windows. The model skill files remain
// authoritative for retirement, concurrent updates and compiled guidance. A
// second persistent store could bring retired signals back after a restart.
#[derive(Default)]
pub(crate) struct SubscriptionFeedback {
    pub(crate) points: i8,
    pub(crate) evidence: u32,
}

impl SubscriptionFeedback {
    pub(crate) fn load(data: &Path, task: &TaskKey, route: &CandidateId) -> anyhow::Result<Self> {
        let library = SubscriptionLearning::for_route(data, route, &task.task_class).library;
        let mut store = LearningStore::in_memory();
        for family in [SkillFamily::Verification, SkillFamily::HumanFeedback] {
            let signals = match library.signals(family) {
                Ok(signals) => signals,
                Err(error) => {
                    tracing::warn!(%error, ?family, "could not read subscription feedback");
                    continue;
                }
            };
            for (run, signal) in signals {
                let id = run.to_string();
                let key = SignalKey::new(task, route, &id);
                if family == SkillFamily::HumanFeedback {
                    let rating = match signal {
                        SkillSignal::Clean => Rating::up(id, key),
                        SkillSignal::NeedsHelp => Rating::down(id, key),
                        SkillSignal::Unknown => continue,
                    };
                    store.record_rating(rating)?;
                } else {
                    let outcome = match signal {
                        SkillSignal::Clean => Outcome::Passed,
                        SkillSignal::NeedsHelp => Outcome::Failed,
                        SkillSignal::Unknown => Outcome::Unverified,
                    };
                    store.record_verification(Verification::new(
                        id,
                        key,
                        outcome,
                        "post-edit suite",
                    ))?;
                }
            }
        }
        // Keep Hosted Auto's bounded point policy. One vote is worth two
        // checks, and balanced evidence is distinct from an untried model.
        let summary = store.summary(task, route, View::Real);
        let votes = 2.0 * summary.rating_total - f64::from(summary.ratings);
        let checks = f64::from(summary.passed) - f64::from(summary.failed);
        Ok(Self {
            points: (2.0 * votes + checks).clamp(-4.0, 4.0) as i8,
            evidence: summary.passed + summary.failed + summary.ratings,
        })
    }

    pub(crate) fn score(&self) -> Option<Score> {
        (self.evidence > 0).then(|| {
            Score::new(
                (f64::from(self.points) + 4.0) / 8.0,
                self.evidence,
                format!("feedback score {:+}", self.points),
            )
        })
    }
}

pub(crate) fn feedback_vote(input: &str) -> Option<SkillSignal> {
    match input.trim() {
        text if text.eq_ignore_ascii_case("feedback: good") => Some(SkillSignal::Clean),
        text if text.eq_ignore_ascii_case("feedback: bad") => Some(SkillSignal::NeedsHelp),
        _ => None,
    }
}

pub(crate) async fn record_vote(
    pool: &SqlitePool,
    data_dir: &Path,
    registry: &ModelRegistry,
    session: SessionId,
    run: RunId,
    vote: SkillSignal,
) -> anyhow::Result<String> {
    let target: Option<(String, String)> = sqlx::query_as(
        "WITH latest AS (
             SELECT prior.session_id, prior.sequence, prior.actor, prior.body
             FROM events current JOIN events prior
             ON prior.session_id = current.session_id AND prior.sequence < current.sequence
             WHERE current.session_id = ? AND json_extract(current.body, '$.type') = 'RunStarted'
             AND json_extract(current.body, '$.run_id') = ?
             AND json_extract(current.actor, '$.type') IN ('Client', 'Human')
             AND json_extract(prior.body, '$.type') = 'RunCompleted'
             ORDER BY prior.sequence DESC LIMIT 1
         )
         SELECT latest.actor, request.body FROM latest JOIN events request
         ON request.session_id = latest.session_id AND request.sequence < latest.sequence
         WHERE json_extract(latest.body, '$.disposition.type') = 'Completed'
         AND json_extract(latest.actor, '$.run_id') = json_extract(latest.body, '$.run_id')
         AND json_extract(request.body, '$.type') = 'RunStarted'
         AND json_extract(request.body, '$.run_id') = json_extract(latest.body, '$.run_id')
         ORDER BY request.sequence DESC LIMIT 1",
    )
    .bind(session.to_string())
    .bind(run.to_string())
    .fetch_optional(pool)
    .await?;
    let Some((actor, request)) = target else {
        return Ok("No new agent answer to rate in this conversation.".into());
    };
    let (
        Actor::Agent { run_id, model, .. },
        EventBody::RunStarted {
            mode, objective, ..
        },
    ) = (
        serde_json::from_str(&actor)?,
        serde_json::from_str(&request)?,
    )
    else {
        return Ok("No new agent answer to rate in this conversation.".into());
    };
    let Some(coordinate) = registry.acp_agent_id(&model) else {
        return Ok("The previous answer has no configured subscription profile to rate.".into());
    };
    let task = classify_difficulty(mode, &objective).task;
    let library = SubscriptionLearning::new(data_dir, coordinate, task).library;
    tokio::task::spawn_blocking(move || library.record(run_id, SkillFamily::HumanFeedback, vote))
        .await??;
    Ok(format!("Feedback saved locally for {model}."))
}

#[cfg(test)]
mod tests;
