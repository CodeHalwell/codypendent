mod exploration;
pub(crate) mod quota;

use agent_framework_router::{CandidateId, Task};
use codypendent_integrations::acp_client::{CODEX_SOL, COPILOT_FUSION};
use codypendent_integrations::acp_registry::{
    agent_id_from_coordinate, agent_model_from_coordinate, AcpRegistryStore,
};
use codypendent_protocol::{ModelId, RunId};
use codypendent_runtime::models::ModelRegistry;
use codypendent_runtime::subscription_health as health;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::path::Path;

use crate::{
    hosted_auto::HostedChoice,
    hosted_difficulty::{HostedDifficulty, HostedTierPreference},
    model_feedback::SubscriptionFeedback,
};

fn supported(coordinate: &str) -> bool {
    let Some(model) = agent_model_from_coordinate(coordinate) else {
        return false;
    };
    let agent = agent_id_from_coordinate(coordinate);
    match agent.as_str() {
        "codex-acp" => model.starts_with("gpt-"),
        "antigravity-acp" => matches!(
            model,
            "gemini-4-neon" | "gemini-4-carbon" | "gemini-4-hydrogen"
        ),
        "claude-acp" => {
            model.starts_with("claude-")
                || matches!(model, "opus" | "sonnet" | "fable" | "opus[1m]")
        }
        "copilot" | "github-copilot-cli" => {
            model == COPILOT_FUSION
                || ["gpt-", "claude-", "gemini-"]
                    .iter()
                    .any(|prefix| model.starts_with(prefix))
        }
        _ => false,
    }
}

struct Candidate {
    id: ModelId,
    key: String,
    route: CandidateId,
    feedback: SubscriptionFeedback,
}

fn eligible(
    ids: &[ModelId],
    mut resolve: impl FnMut(&ModelId) -> Option<CandidateId>,
    mut rating: impl FnMut(&CandidateId) -> SubscriptionFeedback,
) -> Vec<Candidate> {
    let mut seen = HashSet::new();
    ids.iter()
        .filter_map(|id| {
            let route = resolve(id)?;
            seen.insert(route.clone()).then(|| Candidate {
                id: id.clone(),
                key: hex::encode(Sha256::digest(format!(
                    "{}#{}",
                    route.provider, route.model
                ))),
                feedback: rating(&route),
                route,
            })
        })
        .collect()
}

/// Keep the first Codex Sol slot in the configured order. The two releases
/// have separate feedback histories. Only the preferred release competes in
/// ranking and periodic exploration when both are launchable in this tier.
fn prefer_codex_sol(pool: &mut Vec<Candidate>) -> Option<ModelId> {
    let codex = |model: &str| {
        pool.iter().position(|candidate| {
            candidate.route.provider == "codex-acp" && candidate.route.model == model
        })
    };
    let older = codex("gpt-6.1-sol")?;
    let preferred = codex(CODEX_SOL)?;
    if older < preferred {
        pool.swap(older, preferred);
    }
    Some(pool.remove(older.max(preferred)).id)
}

pub(crate) fn choose(
    data: &Path,
    registry: &ModelRegistry,
    primary: &[ModelId],
    stronger: &[ModelId],
    difficulty: HostedDifficulty,
    run: Option<RunId>,
    scope: &str,
) -> Result<HostedChoice, String> {
    if primary.is_empty() || stronger.is_empty() {
        return Err("Hosted Auto needs both primary and stronger subscription tiers".into());
    }
    let store = AcpRegistryStore::new(data);
    // Feedback has historically been shared by a local data profile, across
    // checkouts. Keep that scope and the existing per-task partitions.
    let task = Task::new(
        data.to_string_lossy(),
        difficulty.task,
        run.map_or_else(|| "preview".into(), |id| id.to_string()),
    );
    let now = chrono::Utc::now().timestamp();
    let windows: std::collections::HashMap<_, _> = health::PROVIDERS
        .into_iter()
        .filter_map(|agent| {
            health::read(data, agent)
                .ok()?
                .window
                .filter(|w| w.fresh(now))
                .map(|w| (agent, w.remaining_percent))
        })
        .collect();
    let quota_active = quota::active(data, now);
    let skipped = std::cell::Cell::new(false);
    let resolve = |id: &ModelId| {
        let coordinate = registry.acp_agent_id(id)?;
        let agent = agent_id_from_coordinate(coordinate);
        if windows.get(health::family(&agent)) == Some(&0) {
            return None;
        }
        if quota_active && codypendent_integrations::acp_client::is_copilot_agent(coordinate) {
            skipped.set(true);
            return None;
        }
        if !supported(coordinate) || store.launch_spec(coordinate).is_err() {
            return None;
        }
        let model = agent_model_from_coordinate(coordinate)?;
        Some(CandidateId::new(agent, model))
    };
    let rating = |route: &CandidateId| {
        let mut rating =
            SubscriptionFeedback::load(data, &task.key, route).unwrap_or_else(|error| {
                tracing::warn!(%error, "could not score subscription evidence");
                SubscriptionFeedback::default()
            });
        let key = format!("{scope}:{}:{}", route.provider, route.model);
        let performance = health::weight(data, &key, now);
        let low = windows
            .get(health::family(&route.provider))
            .is_some_and(|p| *p < 10);
        if performance != 0 || low {
            rating.points = (rating.points + performance - i8::from(low)).clamp(-4, 4);
            rating.evidence = rating.evidence.saturating_add(1);
        }
        rating
    };
    let (tier, mut pool) = (difficulty.tier == HostedTierPreference::Primary)
        .then(|| eligible(primary, resolve, rating))
        .filter(|candidates| !candidates.is_empty())
        .map(|candidates| ("primary", candidates))
        .unwrap_or_else(|| ("stronger", eligible(stronger, resolve, rating)));
    let fallback = prefer_codex_sol(&mut pool);
    let picked = exploration::select(data, &task, tier, &pool, run).ok_or_else(|| {
        if skipped.get() {
            return format!("Copilot reported its monthly quota is exhausted. No other subscription is available on the {tier} tier.");
        }
        format!("Hosted Auto found no launchable subscription on the {tier} tier. Check the configured model IDs and connect an agent in Models.")
    })?;
    let id = &picked.model.id;
    let score = picked.model.feedback.points;
    let mut note = format!(
        "Hosted Auto selected `{id}` for {} ({tier} subscription tier, feedback score {score:+}).",
        difficulty.reason
    );
    if skipped.get() {
        note.push_str(" Skipped Copilot after a monthly quota error.");
    }
    if !windows.is_empty() {
        note.push_str(" Considered reported subscription allowances.");
    }
    if let Some(number) = picked.trial {
        note.push_str(&format!(
            " Periodic exploration on selection {number} for {} chose a less-used model.",
            difficulty.task
        ));
    }
    Ok(HostedChoice {
        model: id.clone(),
        retry: None,
        acp_fallback: fallback.filter(|_| {
            picked.model.route.provider == "codex-acp" && picked.model.route.model == CODEX_SOL
        }),
        note,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn subscription_routes_require_a_named_model_and_approved_adapter() {
        for coordinate in [
            "claude-acp@0.66.0#sonnet",
            "codex-acp#gpt-6.1-sol",
            "antigravity-acp@1.4.1#gemini-4-neon",
            "antigravity-acp#gemini-4-carbon",
            "agy#gemini-4-hydrogen",
            "copilot#claude-sonnet-5.5",
            "copilot#auto",
            "github-copilot-cli@1.0.127#auto",
        ] {
            assert!(supported(coordinate), "{coordinate}");
        }
        for coordinate in [
            "claude-acp",
            "opencode#gpt-6.1-sol",
            "ollama#qwen",
            "copilot",
            "copilot#fusion",
            "copilot#auto-other",
            "codex-acp#auto",
            "codex-acp#local",
            "antigravity-acp",
            "antigravity-acp#unknown",
            "antigravity-community#gemini-4-neon",
            "gemini#gemini-4-neon",
        ] {
            assert!(!supported(coordinate), "{coordinate}");
        }
    }

    #[test]
    fn codex_sol_preference_precedes_learned_scores_and_exploration() {
        let data = tempfile::tempdir().unwrap();
        let task = Task::new(data.path().to_string_lossy(), "repair", "run");
        let ids = ["old-alias", "copilot", "new-alias"].map(|s| ModelId(s.into()));
        let resolve = |id: &ModelId| match id.0.as_str() {
            "old-alias" => Some(CandidateId::new("codex-acp", "gpt-6.1-sol")),
            "new-alias" => Some(CandidateId::new("codex-acp", "gpt-6.2-sol")),
            "copilot" => Some(CandidateId::new("copilot", "gpt-6.1-sol")),
            _ => None,
        };
        let rating = |route: &CandidateId| SubscriptionFeedback {
            points: match (route.provider.as_str(), route.model.as_str()) {
                ("codex-acp", "gpt-6.1-sol") => 4,
                ("codex-acp", "gpt-6.2-sol") => 1,
                _ => 0,
            },
            evidence: 1,
        };
        for tier in ["primary", "stronger"] {
            let mut pool = eligible(&ids, resolve, rating);
            if tier == "stronger" {
                pool.reverse();
            }
            assert_eq!(prefer_codex_sol(&mut pool), Some(ids[0].clone()));
            assert_eq!(pool.len(), 2);
            assert_eq!(pool[0].id, ids[2]);
            assert_eq!(pool[0].feedback.points, 1);
            for n in 1..=9 {
                let pick = exploration::select(data.path(), &task, tier, &pool, Some(RunId::new()))
                    .unwrap();
                let trial = matches!(n, 3 | 9);
                assert_eq!(pick.trial, trial.then_some(n));
                assert_eq!(pick.model.id, ids[if trial { 1 } else { 2 }]);
            }
        }
        let mut older_only = eligible(&ids[..2], resolve, rating);
        assert_eq!(prefer_codex_sol(&mut older_only), None);
        assert_eq!(older_only[0].id, ids[0]);
    }

    #[test]
    fn feedback_changes_the_order_without_promoting_an_unavailable_agent() {
        let ids = ["first", "second", "offline"].map(|s| ModelId(s.into()));
        let data = tempfile::tempdir().unwrap();
        let task = Task::new(data.path().to_string_lossy(), "repair", "preview");
        let rating = |route: &CandidateId| SubscriptionFeedback {
            points: if route.provider == "first" { -2 } else { 1 },
            evidence: 1,
        };
        let pool = eligible(
            &ids,
            |id| (id.0 != "offline").then(|| CandidateId::new(&id.0, "same-model")),
            rating,
        );
        assert_eq!(pool.len(), 2);
        let choice = exploration::select(data.path(), &task, "primary", &pool, None).unwrap();
        assert_eq!(choice.model.id, ids[1]);
        assert!(eligible(&ids, |_| None, rating).is_empty());
        assert_eq!(
            eligible(
                &ids,
                |_| Some(CandidateId::new("alias", "same-model")),
                rating
            )
            .len(),
            1
        );
    }
}
