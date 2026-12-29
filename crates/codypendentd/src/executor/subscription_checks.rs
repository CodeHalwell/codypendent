mod command;

use super::{AcpRunCompletion, AcpRunSink, FrameworkAgentRuntime, RunContext, RuntimeExecutor};
use crate::model_feedback::{requested_suite, Evidence};
use codypendent_protocol::{AgentMode, EventBody, RunState, ToolOutcome};
use codypendent_runtime::build_checks::{
    observed_command, observed_suite, requested_checks, Baseline, VerificationStatus,
};
use serde_json::{json, Value};
use std::sync::Arc;

pub(super) struct Requested {
    runtime: Arc<FrameworkAgentRuntime>,
    context: Arc<RunContext>,
    baseline: Baseline,
    suites: Vec<String>,
    attempts: Vec<Attempt>,
}

#[derive(serde::Serialize)]
struct Attempt {
    tool: String,
    #[serde(serialize_with = "digest_command", rename = "command_sha256")]
    command: String,
    start_tree: Option<String>,
    end_tree: Option<String>,
    summary: Option<bool>,
    result: Option<bool>,
    combined: bool,
    closed: bool,
    test_count: Option<u64>,
}

fn digest_command<S: serde::Serializer>(command: &str, serializer: S) -> Result<S::Ok, S::Error> {
    use sha2::{Digest, Sha256};
    serializer.serialize_str(&hex::encode(Sha256::digest(command.as_bytes())))
}

impl Attempt {
    fn outcome(&self, status: &ToolOutcome) -> Option<bool> {
        match (status, self.summary) {
            (ToolOutcome::Succeeded, Some(value)) if !self.combined => Some(value),
            (ToolOutcome::Failed { .. }, _) => Some(false),
            _ => None,
        }
    }
}

fn status(suites: &[String], attempts: &[Attempt], current: Option<&str>) -> VerificationStatus {
    use VerificationStatus::*;
    // Voluntary checks can fail as well. A passing requested suite may
    // not hide an unrelated failure or silently reuse an earlier tree.
    let mut complete = !attempts.is_empty();
    let commands = suites
        .iter()
        .chain(attempts.iter().map(|a| &a.command))
        .collect::<std::collections::HashSet<_>>();
    for suite in commands {
        let mut proven = false;
        for check in attempts.iter().rev().filter(|a| &a.command == suite) {
            if check.result == Some(false) {
                return Failed;
            }
            if check.closed
                && check.result == Some(true)
                && current.is_some()
                && check.start_tree.as_deref() == current
                && check.end_tree.as_deref() == current
            {
                proven = true;
                break;
            }
            complete = false;
        }
        complete &= proven;
    }
    if complete {
        Verified
    } else {
        Unverified
    }
}

// An offline workspace may print many libtest summaries, including empty
// doctest binaries. Count passed cases across them and reject malformed or
// conflicting summaries instead of treating any isolated “passed” as proof.
fn cargo_test_count(output: &str) -> Option<u64> {
    let mut total = 0u64;
    for line in output
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("test result:"))
    {
        let (passed, rest) = line
            .strip_prefix("test result: ok. ")?
            .split_once(" passed; ")?;
        if !rest.starts_with("0 failed; ") || !passed.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        total = total.checked_add(passed.parse::<u64>().ok()?)?;
    }
    (total > 0).then_some(total)
}

impl Requested {
    pub(super) async fn prepare(
        runtime: &Arc<FrameworkAgentRuntime>,
        context: &Arc<RunContext>,
    ) -> Option<Self> {
        if context.mode != AgentMode::Build {
            return None;
        }
        let mut suites = requested_checks(&context.objective);
        if let Some(command) = runtime.subscription_test_command(context).await {
            let suite = command.join(" ");
            if requested_suite(&context.objective, &command) && !suites.contains(&suite) {
                suites.push(suite);
            }
        }
        let baseline = runtime.build_baseline(context).await;
        Some(Self {
            runtime: runtime.clone(),
            context: context.clone(),
            baseline,
            suites,
            attempts: Vec::new(),
        })
    }

    pub(super) fn worktree(&self) -> &std::path::Path {
        &self.context.worktree
    }

    pub(super) fn guidance(&self) -> String {
        if self.suites.is_empty() {
            return String::new();
        }
        format!("\nFinish edits before verification. Run each requested command below separately in the foreground, without pipes or embedded edits. Wait for the test summary in the same terminal call. If the tool moves a check to the background, rerun it in the foreground for verification. Report actual outcomes.\n{}", self.suites.join("\n"))
    }

    pub(super) async fn start(&mut self, tool: &str, command: &str) {
        let command = command.trim();
        let single = observed_command(command);
        let Some(suite) = self
            .suites
            .iter()
            .find(|suite| command == *suite || command::combined_suite(command, suite))
            .or(single.as_ref())
        else {
            if let Some(attempt) = self.attempts.iter_mut().find(|a| a.tool == tool) {
                attempt.combined = true;
                attempt.result = None;
            }
            return;
        };
        let combined = command != suite && single.as_ref() != Some(suite);
        if let Some(attempt) = self.attempts.iter_mut().find(|a| a.tool == tool) {
            if attempt.command != *suite || attempt.combined != combined {
                attempt.combined = true;
                attempt.result = None;
            }
            return;
        }
        let start_tree = self.runtime.subscription_tree(&self.context).await.ok();
        self.attempts.push(Attempt {
            tool: tool.into(),
            command: suite.clone(),
            start_tree,
            end_tree: None,
            summary: None,
            result: None,
            combined,
            closed: false,
            test_count: None,
        });
    }

    pub(super) fn output(&mut self, tool: &str, output: &str) {
        if let Some(check) = self
            .attempts
            .iter_mut()
            .find(|a| a.tool == tool && !a.closed)
        {
            if check.command.contains(" -m unittest") {
                check.summary = command::unittest_outcome(output.trim_end());
                check.test_count = output.lines().find_map(|line| {
                    line.strip_prefix("Ran ")?
                        .split_whitespace()
                        .next()?
                        .parse()
                        .ok()
                });
            } else {
                check.summary = observed_suite(&check.command, output);
                if check
                    .command
                    .split_ascii_whitespace()
                    .take(2)
                    .eq(["cargo", "test"])
                {
                    check.test_count = cargo_test_count(output);
                    if check.summary == Some(true) && check.test_count.is_none() {
                        check.summary = None;
                    }
                }
            }
        }
    }

    pub(super) async fn event(&mut self, event: &EventBody) {
        match event {
            EventBody::ToolStarted { tool, label, .. }
            | EventBody::ToolUpdated { tool, label, .. } => {
                if let Some(command) = label.as_deref().and_then(|s| s.strip_prefix("Terminal · "))
                {
                    if self.suites.iter().any(|suite| suite == command)
                        || observed_command(command).is_some()
                    {
                        self.start(tool, command).await;
                    }
                }
            }
            EventBody::ToolCompleted { tool, outcome, .. } => {
                if let Some(check) = self
                    .attempts
                    .iter_mut()
                    .find(|a| a.tool == *tool && !a.closed)
                {
                    check.closed = true;
                    check.result = check.outcome(outcome);
                    check.end_tree = self.runtime.subscription_tree(&self.context).await.ok();
                }
            }
            _ => {}
        }
    }
}

impl RuntimeExecutor {
    pub(super) async fn subscription_evidence(
        &self,
        sink: &AcpRunSink,
        completion: &AcpRunCompletion,
    ) -> (Evidence, VerificationStatus, Value) {
        use VerificationStatus::*;
        if completion.state != RunState::Completed || sink.cancellation.is_cancelled() {
            return (
                Evidence::default(),
                Unverified,
                json!({"status":Unverified}),
            );
        }
        let mut evidence = Evidence::read(&self.pool, sink.session_id, sink.run_id)
            .await
            .unwrap_or_else(|error| {
                tracing::warn!(%error,"could not read subscription evidence");
                Evidence::default()
            });
        let Some(check) = &sink.verification else {
            evidence.set_check(None);
            return (evidence, NotApplicable, json!({"status":NotApplicable}));
        };
        let tree = if check.attempts.is_empty() {
            None
        } else {
            check.runtime.subscription_tree(&check.context).await.ok()
        };
        let mut result = status(&check.suites, &check.attempts, tree.as_deref());
        if sink.rejections.declined {
            result = Blocked;
        }
        if result == Verified {
            result = check.baseline.verify(&check.context.worktree);
        }
        evidence.set_check(match result {
            Verified if !completion.changed_files.is_empty() => Some(true),
            Failed => Some(false),
            _ => None,
        });
        (
            evidence,
            result,
            json!({"status":result,"tree":tree,"required_checks":check.suites,"receipts":check.attempts}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn codex_cargo_receipt_counts_only_consistent_nonempty_results() {
        let summary = |n| {
            format!("test result: ok. {n} passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s")
        };
        let output = format!("{}\n{}\n{}\n", summary(3), summary(2), summary(0));
        assert_eq!(observed_suite("cargo test --offline", &output), Some(true));
        assert_eq!(cargo_test_count(&output), Some(5));
        assert_eq!(cargo_test_count(&summary(0)), None);
        assert_eq!(
            cargo_test_count("test result: ok. 5 passed; 1 failed; 0 ignored"),
            None
        );
        let failed = format!("{output}test result: FAILED. 0 passed; 1 failed; 0 ignored");
        assert_eq!(cargo_test_count(&failed), None);
        assert_eq!(observed_suite("cargo test --offline", &failed), Some(false));
    }

    #[test]
    fn evidence_needs_each_exact_suite_and_final_tree() {
        let attempt = |name: &str, result: Option<bool>| Attempt {
            tool: name.into(),
            command: name.into(),
            start_tree: Some("T".into()),
            end_tree: Some("T".into()),
            summary: result,
            result,
            combined: false,
            closed: true,
            test_count: None,
        };
        let suites = vec!["a".into(), "b".into()];
        let mut checks = vec![attempt("a", Some(false)), attempt("b", Some(true))];
        assert_eq!(
            status(&suites, &checks, Some("T")),
            VerificationStatus::Failed
        );
        assert_eq!(
            status(&["b".into()], &checks, Some("T")),
            VerificationStatus::Failed
        );
        checks.push(attempt("a", Some(true)));
        assert_eq!(
            status(&suites, &checks, Some("T")),
            VerificationStatus::Verified
        );
        assert_eq!(
            status(&suites, &checks, Some("X")),
            VerificationStatus::Failed
        );
        let mut c = attempt("a", None);
        assert_eq!(c.outcome(&ToolOutcome::Succeeded), None);
        c.summary = Some(true);
        c.combined = true;
        assert_eq!(c.outcome(&ToolOutcome::Succeeded), None);
    }
}
