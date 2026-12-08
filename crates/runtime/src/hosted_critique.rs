use std::path::Path;
use std::time::Duration;

use async_trait::async_trait;
use codypendent_protocol::ModelId;
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::agent::ModelUsage;
use crate::hosted_test_preservation::SuppliedTests;
use crate::hosted_verification::{RequiredChecks, TestRunner};

pub const HOSTED_CRITIQUE_RESERVATION_NOTE: &str = "Hosted Critique execution reserved";
pub const HOSTED_CRITIQUE_REVIEW_NOTE: &str = "Hosted Critique review reserved";
pub(crate) const CANDIDATE_TREE: &str = "hosted_critique_candidate_tree";
pub(crate) const CRITIC_TIMEOUT: Duration = Duration::from_secs(45);
pub(crate) const MAX_PATCH_BYTES: usize = 96 * 1024;
pub(crate) const MAX_OBJECTIVE_BYTES: usize = 16 * 1024;
const MAX_FEEDBACK_BYTES: usize = 4096;

#[async_trait]
pub trait HostedPatchCritic: Send + Sync {
    fn model_id(&self) -> ModelId;
    async fn critique(&self, input: &HostedCritiqueInput) -> HostedCritiqueOutcome;
}

#[derive(Debug, Serialize)]
pub struct HostedCritiqueInput {
    pub objective: String,
    pub patch: String,
    pub patch_sha256: String,
    pub tests: Vec<HostedCritiqueTest>,
}

#[derive(Clone, Debug, Serialize)]
pub struct HostedCritiqueTest {
    pub command: String,
    pub exit_code: i32,
    pub stdout_artifact: Option<String>,
    pub stderr_artifact: Option<String>,
}

#[derive(Debug)]
pub struct HostedCritiqueOutcome {
    pub verdict: Result<HostedCritiqueVerdict, String>,
    pub usage: Option<ModelUsage>,
    pub reported_model: Option<ModelId>,
}

#[derive(Debug)]
pub enum HostedCritiqueVerdict {
    Accept { reason: String },
    Revise { feedback: String },
    Reject { reason: String },
}

pub(crate) struct ReviewInstruction {
    pub(crate) decision: &'static str,
    pub(crate) feedback: String,
}

impl HostedCritiqueVerdict {
    pub(crate) fn revision(self) -> anyhow::Result<ReviewInstruction> {
        let (decision, feedback) = match self {
            Self::Accept { reason } => ("accept", reason),
            Self::Revise { feedback } => ("revise", feedback),
            Self::Reject { .. } => anyhow::bail!("critic rejected the verified draft"),
        };
        anyhow::ensure!(
            !feedback.trim().is_empty() && feedback.len() <= MAX_FEEDBACK_BYTES,
            "critic returned feedback outside the allowed bounds"
        );
        Ok(ReviewInstruction { decision, feedback })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct CandidateTree {
    pub(crate) base: String,
    pub(crate) tree: String,
}

pub(crate) struct CritiqueCandidate {
    pub(crate) tree: CandidateTree,
    pub(crate) patch: String,
    pub(crate) sha256: String,
    pub(crate) tests: Vec<HostedCritiqueTest>,
    pub(crate) reused_draft_evidence: bool,
}

impl CritiqueCandidate {
    pub(crate) fn new(
        tree: CandidateTree,
        patch: Vec<u8>,
        tests: Vec<HostedCritiqueTest>,
    ) -> anyhow::Result<Self> {
        anyhow::ensure!(!patch.is_empty(), "candidate has no patch");
        let sha256 = hex::encode(Sha256::digest(&patch));
        let patch = String::from_utf8(patch)?;
        Ok(Self {
            tree,
            patch,
            sha256,
            tests,
            reused_draft_evidence: false,
        })
    }

    pub(crate) fn input(&self, objective: &str) -> HostedCritiqueInput {
        HostedCritiqueInput {
            objective: objective.to_owned(),
            patch: self.patch.clone(),
            patch_sha256: self.sha256.clone(),
            tests: self.tests.clone(),
        }
    }
}

pub(crate) struct HostedCritique<'a> {
    pub(crate) critic: &'a dyn HostedPatchCritic,
    pub(crate) original_base: String,
    pub(crate) revision_start: Option<usize>,
    pub(crate) published: Option<CritiqueCandidate>,
    pub(crate) required: RequiredChecks,
    pub(crate) supplied: SuppliedTests,
}

impl HostedCritique<'_> {
    pub(crate) fn evidence(
        &self,
        worktree: &Path,
        actions: &[Value],
        tree: &CandidateTree,
    ) -> anyhow::Result<Vec<HostedCritiqueTest>> {
        anyhow::ensure!(
            tree.base == self.original_base,
            "candidate base changed during Critique"
        );
        let Some(revision_start) = self.revision_start else {
            return self.required.critique_draft_evidence(actions, &tree.tree);
        };
        self.verified_evidence(worktree, &actions[revision_start..], tree)
    }

    pub(crate) fn verified_evidence(
        &self,
        worktree: &Path,
        actions: &[Value],
        tree: &CandidateTree,
    ) -> anyhow::Result<Vec<HostedCritiqueTest>> {
        let changed = self.supplied.changes(worktree);
        anyhow::ensure!(
            changed.is_empty(),
            "{}",
            changed
                .iter()
                .take(8)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        );
        self.required.critique_evidence(actions, &tree.tree)
    }

    pub(crate) fn bind_receipts(
        before: CandidateTree,
        after: CandidateTree,
        actions: &mut [Value],
    ) {
        if before == after {
            for result in actions
                .iter_mut()
                .filter_map(|action| action.get_mut("command_result"))
            {
                result[CANDIDATE_TREE] = Value::String(after.tree.clone());
            }
        }
    }
}

pub(crate) fn is_candidate_test(tool: &str, input: &Value) -> bool {
    if tool == "repository.test" {
        return true;
    }
    if tool != "shell.run" {
        return false;
    }
    let program = input["program"]
        .as_str()
        .and_then(|program| Path::new(program).file_name()?.to_str());
    let args: Vec<_> = input["args"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|arg| arg.as_str().map(str::to_owned))
        .collect();
    TestRunner::from_command(program, &args).is_some()
}
