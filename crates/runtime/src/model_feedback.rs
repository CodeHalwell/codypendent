//! Operational evidence used to select model-specific procedures across runs.
//! No prompts, source paths or model-generated prose leave the runtime here.
use async_trait::async_trait;
use codypendent_protocol::{RunDisposition, RunId};
use serde_json::Value;

pub(crate) mod discard;

#[derive(Clone, Copy, Default)]
pub struct SkillContext {
    pub navigation: bool,
    pub verification: bool,
    pub tools: bool,
}

/// Some(true) records a clean exercise of a skill; None means insufficient evidence.
#[derive(Default, Debug, PartialEq)]
pub struct SkillObservations {
    pub navigation: Option<bool>,
    pub verification: Option<bool>,
    pub tools: Option<bool>,
}

#[derive(Debug, Default)]
pub struct ActiveGuidance {
    pub text: String,
    pub verification: bool,
}

const REVIEW_AFTER_CHECK: &str = "The first passing check after an edit is in. Compare the tested examples with the contract. Pick the least-exercised branch at the public entry point. Predict its observable result independently of the current code and check it within the user's testing limits. If existing tests already exercise it, use that evidence. After any further edits, rerun the requested checks.";

impl ActiveGuidance {
    pub(crate) fn review_after_check(
        &mut self,
        actions: &[Value],
        batch_start: usize,
    ) -> Option<&'static str> {
        if !self.verification || !actions[batch_start..].iter().any(is_check) {
            return None;
        }
        if !actions.iter().any(is_edit) || verification(actions, true) != Some(true) {
            return None;
        }
        self.verification = false;
        Some(REVIEW_AFTER_CHECK)
    }
}

#[async_trait]
pub trait ModelFeedback: Send + Sync {
    async fn guidance(&self, context: SkillContext) -> ActiveGuidance;
    async fn record(&self, run: RunId, observations: SkillObservations);
}

fn navigation(actions: &[Value], completed: bool) -> Option<bool> {
    let mut read = false;
    let mut failures = 0;
    for action in actions {
        if matches!(
            action["tool"].as_str(),
            Some(
                "graph.project"
                    | "workspace.search"
                    | "workspace.read_file"
                    | "workspace.list_directory"
            )
        ) {
            match action["outcome"].as_str() {
                Some("succeeded") => read = true,
                Some("failed") => failures += 1,
                _ => return None,
            }
        }
    }
    if failures >= 2 || (completed && actions.is_empty()) {
        Some(false)
    } else if completed && read && failures == 0 {
        Some(true)
    } else {
        None
    }
}

fn verification(actions: &[Value], completed: bool) -> Option<bool> {
    let last_edit = actions.iter().rposition(is_edit);
    let Some(last_check) = actions.iter().rposition(is_check) else {
        return (completed && last_edit.is_some()).then_some(false);
    };
    if last_edit.is_some_and(|edit| edit > last_check) {
        return completed.then_some(false);
    }
    // A process receipt establishes execution. A nonzero exit can be a real
    // product failure, so it does not count against the model's procedure.
    let receipt = &actions[last_check]["command_result"];
    (receipt["exit_code"] == 0 && receipt["timed_out"] != true).then_some(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn boundary_review_follows_only_a_fresh_post_edit_pass_and_runs_once() {
        let mut guide = ActiveGuidance {
            verification: true,
            ..Default::default()
        };
        let check =
            json!({"tool":"repository.test","command_result":{"exit_code":0,"timed_out":false}});
        let edit = json!({"tool":"workspace.edit_file","outcome":"succeeded"});
        let fail = json!({"tool":"repository.test","command_result":{"exit_code":1}});
        let mut actions = vec![check.clone()];
        assert!(guide.review_after_check(&actions, 0).is_none());
        actions.push(edit);
        assert!(guide.review_after_check(&actions, 0).is_none());
        actions.push(fail);
        assert!(guide.review_after_check(&actions, 2).is_none());
        actions.push(check);
        assert!(guide.review_after_check(&actions, 4).is_none());
        assert!(ActiveGuidance::default()
            .review_after_check(&actions, 3)
            .is_none());
        assert!(guide.review_after_check(&actions, 3).is_some());
        assert!(guide.review_after_check(&actions, 3).is_none());
    }

    #[test]
    fn verification_requires_a_process_after_the_last_edit() {
        let edit = json!({"tool":"workspace.edit_file","outcome":"succeeded"});
        let receipt =
            json!({"tool":"repository.test","command_result":{"exit_code":0,"timed_out":false}});
        let failed = json!({"tool":"repository.test","command_result":{"exit_code":1}});
        let claim = json!({"tool":"repository.test","outcome":"succeeded"});
        assert_eq!(verification(&[claim], true), None);
        assert_eq!(verification(std::slice::from_ref(&edit), true), Some(false));
        assert_eq!(
            verification(&[receipt.clone(), edit.clone()], true),
            Some(false)
        );
        assert_eq!(verification(&[edit.clone(), failed], true), None);
        assert_eq!(verification(&[edit, receipt], true), Some(true));
    }

    #[test]
    fn navigation_votes_only_on_relevant_observations_and_honours_cancellation() {
        let scope = SkillContext {
            navigation: true,
            tools: true,
            verification: false,
        };
        let done = RunDisposition::Completed { summary: None };
        assert_eq!(observe(scope, &[], &done, false).navigation, Some(false));
        let read = json!({"tool":"graph.project","outcome":"succeeded"});
        let miss = json!({"tool":"workspace.read_file","outcome":"failed"});
        assert_eq!(
            observe(scope, std::slice::from_ref(&miss), &done, false).navigation,
            None
        );
        assert_eq!(
            observe(scope, &[miss.clone(), miss], &done, false).navigation,
            Some(false)
        );
        assert_eq!(
            observe(scope, std::slice::from_ref(&read), &done, true),
            SkillObservations {
                navigation: Some(true),
                tools: Some(false),
                verification: None
            }
        );
        assert_eq!(
            observe(
                scope,
                &[read],
                &RunDisposition::Cancelled { reason: None },
                true
            ),
            SkillObservations::default()
        );
    }
}

pub(crate) fn is_edit(a: &Value) -> bool {
    matches!(
        a["tool"].as_str(),
        Some("git.apply_patch" | "workspace.edit_file" | "workspace.write_file")
    ) && a["outcome"] == "succeeded"
}

fn is_check(a: &Value) -> bool {
    a["command_result"]["test_runner"].is_string()
        || (a["tool"] == "repository.test" && a["command_result"].is_object())
}

pub(crate) fn observe(
    scope: SkillContext,
    actions: &[Value],
    disposition: &RunDisposition,
    switched: bool,
) -> SkillObservations {
    if matches!(disposition, RunDisposition::Cancelled { .. }) {
        return SkillObservations::default();
    }
    let completed = matches!(disposition, RunDisposition::Completed { .. });
    SkillObservations {
        navigation: scope
            .navigation
            .then(|| navigation(actions, completed))
            .flatten(),
        verification: scope
            .verification
            .then(|| verification(actions, completed))
            .flatten(),
        tools: if !scope.tools {
            None
        } else if switched {
            Some(false)
        } else if completed && actions.iter().any(|a| a["outcome"] == "succeeded") {
            Some(true)
        } else {
            None
        },
    }
}
