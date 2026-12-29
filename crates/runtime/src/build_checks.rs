use crate::agent::hash_json;
use crate::hosted_critique::CANDIDATE_TREE;
use crate::hosted_verification::{RequiredChecks, TestRunner, AUTO_TREE};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::Path;

/// A terminal model turn and evidence for a candidate are independent.
#[derive(Debug, Clone, Copy, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VerificationStatus {
    NotApplicable,
    Unverified,
    Blocked,
    Failed,
    Verified,
}

impl VerificationStatus {
    pub fn note(self) -> &'static str {
        match self {
            Self::NotApplicable => "No build verification requested.",
            Self::Unverified => {
                "Build unverified. No complete passing evidence for the final changes."
            }
            Self::Blocked => "Build verification blocked. A check was declined or unavailable.",
            Self::Failed => {
                "Build verification failed. A check failed or timed out, or supplied tests changed."
            }
            Self::Verified => "Build checks passed on the final changes.",
        }
    }
}

pub fn requested_checks(objective: &str) -> Vec<String> {
    crate::hosted_verification::explicit_commands(objective)
        .into_iter()
        .map(|(_, command)| command)
        .collect()
}

/// Match individual runner invocations only. Shell pipelines and operators
/// need independent process receipts and cannot be credited as a passing suite.
pub fn observed_command(command: &str) -> Option<String> {
    let argv = crate::hosted_verification::required_argv(command)?;
    argv.iter()
        .copied()
        .eq(command.split_ascii_whitespace())
        .then(|| argv.join(" "))
}

/// The adapter can report tool success without running any tests. Demand a
/// runner-specific summary as well as a successful terminal status.
pub fn observed_suite(command: &str, output: &str) -> Option<bool> {
    let mut words = command.split_ascii_whitespace();
    let program = words.next()?.rsplit('/').next()?;
    let args = words.map(str::to_string).collect::<Vec<_>>();
    let runner = TestRunner::from_command(Some(program), &args)?;
    runner.reported_outcome(output)
}

/// The model's original request is a safe fallback key for denials without
/// a process receipt. Never persist raw argument or environment values.
pub(crate) fn mark_attempt(
    actions: &mut [Value],
    request: &str,
    before: Option<&str>,
    after: Option<&str>,
) {
    for action in actions {
        action["check_request"] = json!(request);
        if let Some(receipt) = action.get_mut("command_result") {
            receipt["start_tree"] = json!(before);
            receipt["end_tree"] = json!(after);
            if before.is_some() && before == after {
                receipt[AUTO_TREE] = json!(before);
            }
        }
    }
}

pub(crate) struct Plan {
    pub required: RequiredChecks,
    pub names: Vec<String>,
}

impl Plan {
    pub fn new(objective: &str, worktree: &Path) -> Self {
        Self {
            required: RequiredChecks::from_objective(objective, worktree),
            names: requested_checks(objective),
        }
    }

    pub fn assess(&self, actions: &[Value], tree: Option<&str>) -> VerificationStatus {
        use VerificationStatus::*;
        let mut seen = HashSet::new();
        let mut requests = HashSet::new();
        let mut blocked = false;
        let mut incomplete = false;
        let mut passed = false;
        for action in actions.iter().rev() {
            let Some(request) = action["check_request"].as_str() else {
                continue;
            };
            let receipt = &action["command_result"];
            let latest = requests.insert(request);
            let (Some(command), Some(scope)) = (
                receipt["argv_sha256"].as_str(),
                receipt["command_scope_sha256"].as_str(),
            ) else {
                if latest {
                    blocked = true;
                }
                continue;
            };
            if seen.contains(&(command, scope)) {
                continue;
            }
            if receipt["timed_out"] == true
                || receipt["exit_code"].as_i64().is_some_and(|code| code != 0)
                || action["outcome"] == "failed"
            {
                return Failed;
            }
            let bound = receipt[AUTO_TREE]
                .as_str()
                .or_else(|| receipt[CANDIDATE_TREE].as_str());
            if tree.is_none()
                || bound != tree
                || receipt["test_passed"] != true
                || receipt["exit_code"] != 0
                || action["outcome"] != "succeeded"
            {
                incomplete = true;
            } else {
                // A later empty, stale or interrupted run cannot erase the
                // earlier failure. Only this final-tree pass can do that.
                seen.insert((command, scope));
                passed = true;
            }
        }
        if blocked {
            Blocked
        } else if incomplete || !passed || !self.required.assess(actions).is_empty() {
            Unverified
        } else {
            Verified
        }
    }
}

pub(crate) fn request_key(tool: &str, args: &Value) -> String {
    hash_json(&(tool, args))
}

#[cfg(test)]
mod tests {
    use super::*;
    use VerificationStatus::*;
    fn run(suite: &str, code: i64) -> Value {
        json!({"tool":"shell.run","check_request":suite,"outcome":if code==0 {"succeeded"}else{"failed"},"command_result":{"test_runner":"cargo test","argv_sha256":suite,"command_scope_sha256":"root","exit_code":code,"timed_out":false,"test_passed":code==0,"test_failed":code!=0, "hosted_auto_candidate_tree":"T"}})
    }
    #[test]
    fn every_suite_requires_its_own_final_tree_pass() {
        let plan = Plan::new("Repair a module", Path::new("."));
        let assess = |actions: &[Value]| plan.assess(actions, Some("T"));
        let a = run("a", 1);
        let b = run("b", 0);
        assert_eq!(assess(&[]), Unverified);
        assert_eq!(assess(&[a.clone(), b.clone()]), Failed);
        assert_eq!(assess(&[a, b.clone(), run("a", 0)]), Verified);
        assert_eq!(
            assess(&[json!({"check_request":"a","outcome":"denied"}), b.clone()]),
            Blocked
        );
        assert_eq!(
            plan.assess(std::slice::from_ref(&b), Some("other")),
            Unverified
        );
        let mut empty = b.clone();
        empty["command_result"]["test_passed"] = json!(false);
        assert_eq!(assess(std::slice::from_ref(&empty)), Unverified);
        assert_eq!(assess(&[run("b", 1), empty]), Failed);
        let mut stale = b.clone();
        stale["command_result"][AUTO_TREE] = json!("previous");
        assert_eq!(assess(&[run("b", 1), stale]), Failed);
        let mut timeout = b;
        timeout["command_result"]["timed_out"] = json!(true);
        assert_eq!(assess(&[timeout]), Failed);
    }
    #[test]
    fn explicit_commands_and_empty_collections() {
        assert_eq!(
            requested_checks("Run `cargo test` and `pytest -q`."),
            ["cargo test", "pytest -q"]
        );
        assert_eq!(
            requested_checks("Fix this. Run cargo test."),
            ["cargo test"]
        );
        assert!(requested_checks("Fix this. Do not run cargo test.").is_empty());
        assert_eq!(
            requested_checks("Run cargo test parser and pytest tests/db.py."),
            ["cargo test parser", "pytest tests/db.py"]
        );
        assert!(observed_command("cargo test | tail").is_none());
        assert_eq!(
            observed_suite("cargo test", "test result: ok. 0 passed"),
            None
        );
        assert_eq!(
            observed_suite("cargo test", "test result: ok. 3 passed"),
            Some(true)
        );
        assert_eq!(
            observed_suite("python3 -m unittest", "Ran 0 tests in 0.001s\nOK"),
            None
        );
    }
}

/// Immutable review evidence from a completed Build in this same session.
pub struct PriorBuild {
    pub launch: String,
    pub terminal: String,
    pub patch: Vec<u8>,
}

/// The daemon keeps this opaque snapshot beside the external agent session.
pub struct Baseline(Option<crate::hosted_test_preservation::SuppliedTests>);
impl Baseline {
    pub(crate) async fn capture(
        root: std::path::PathBuf,
        objective: String,
        scope: codypendent_daemon::policy::PathScope,
        inherited: std::collections::BTreeMap<std::path::PathBuf, [u8; 32]>,
    ) -> Self {
        Self(
            tokio::task::spawn_blocking(move || {
                crate::hosted_test_preservation::SuppliedTests::capture_with_inherited(
                    &root, &objective, &scope, &inherited,
                )
            })
            .await
            .ok()
            .and_then(|result| result.ok()),
        )
    }
    pub fn verify(&self, root: &Path) -> VerificationStatus {
        match &self.0 {
            Some(tests) if tests.changes(root).is_empty() => VerificationStatus::Verified,
            Some(_) => VerificationStatus::Failed,
            None => VerificationStatus::Blocked,
        }
    }
}
