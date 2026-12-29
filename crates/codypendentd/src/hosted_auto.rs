use codypendent_daemon::executor::RunLaunch;
use codypendent_protocol::{ModelId, RunId, HOSTED_AUTO_MODEL_ID, HOSTED_CRITIQUE_MODEL_ID};
use codypendent_runtime::{
    harness_profile::is_hosted_auto_route,
    models::{ModelConfig, ModelRegistry},
};
use serde::Deserialize;
use std::collections::HashSet;

use crate::hosted_difficulty::{HostedDifficulty, HostedTierPreference, DIFFICULTY_POLICY};

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HostedAutoConfig {
    #[serde(default)]
    pub(crate) subscriptions: bool,
    primary: HostedTier,
    stronger: HostedTier,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum HostedTier {
    One(ModelId),
    Ordered(Vec<ModelId>),
}

impl HostedTier {
    fn ids(&self) -> &[ModelId] {
        match self {
            Self::One(id) => std::slice::from_ref(id),
            Self::Ordered(ids) => ids,
        }
    }
}

pub(crate) struct HostedChoice {
    pub model: ModelId,
    pub retry: Option<ModelId>,
    /// Same subscription, selectable before the first prompt if the live
    /// catalog lacks the preferred model. Never used for a verification retry.
    pub acp_fallback: Option<ModelId>,
    pub note: String,
}

pub(crate) fn is_hosted_auto(launch: &RunLaunch) -> bool {
    launch
        .model
        .as_ref()
        .is_some_and(|id| id.0 == HOSTED_AUTO_MODEL_ID)
}

impl HostedAutoConfig {
    pub(crate) async fn select(
        &self,
        data: &std::path::Path,
        registry: &ModelRegistry,
        difficulty: HostedDifficulty,
        run: Option<RunId>,
        scope: &str,
    ) -> Result<HostedChoice, String> {
        if self.subscriptions {
            return crate::subscription_auto::choose(
                data,
                registry,
                self.primary.ids(),
                self.stronger.ids(),
                difficulty,
                run,
                scope,
            );
        }
        self.choose(registry, difficulty).await
    }

    fn validate_routes(&self, registry: &ModelRegistry) -> Result<(), String> {
        let primary = self.primary.ids();
        let stronger = self.stronger.ids();
        if primary.is_empty() || stronger.is_empty() {
            return Err("Hosted Auto needs at least one primary and one stronger model".into());
        }
        let mut seen = HashSet::new();
        for id in primary.iter().chain(stronger) {
            let model = hosted_config(registry, id)?;
            let identity = (model.model.as_str(), model.base_url.trim_end_matches('/'));
            if !seen.insert(identity) {
                return Err(format!("Hosted Auto model `{id}` duplicates another route"));
            }
        }
        Ok(())
    }

    pub(crate) async fn choose(
        &self,
        registry: &ModelRegistry,
        difficulty: HostedDifficulty,
    ) -> Result<HostedChoice, String> {
        self.validate_routes(registry)?;
        if difficulty.tier == HostedTierPreference::Stronger {
            let model = first_ready(registry, self.stronger.ids()).await.map_err(|error| {
                format!(
                    "Hosted Auto needs the stronger tier for this task ({}). No stronger model is available. {error}",
                    difficulty.reason,
                )
            })?;
            return Ok(HostedChoice {
                model: model.clone(),
                retry: None,
                acp_fallback: None,
                note: format!(
                    "Hosted Auto selected `{model}` (stronger tier; {}; {DIFFICULTY_POLICY}).",
                    difficulty.reason,
                ),
            });
        }
        let (primary_check, stronger_check) = tokio::join!(
            first_ready(registry, self.primary.ids()),
            first_ready(registry, self.stronger.ids()),
        );
        let (model, retry, route) = match (primary_check, stronger_check) {
            (Ok(primary), Ok(stronger)) => (primary, Some(stronger.clone()), "primary tier"),
            (Ok(primary), Err(_)) => (primary, None, "primary tier; stronger tier unavailable"),
            (Err(_), Ok(stronger)) => (stronger, None, "stronger tier; primary tier unavailable"),
            (Err(primary_error), Err(stronger_error)) => {
                return Err(format!(
                    "Hosted Auto could not start a hosted model. Primary: {primary_error}. Stronger: {stronger_error}"
                ));
            }
        };
        let note = format!(
            "Hosted Auto selected `{model}` ({route}; {}; {DIFFICULTY_POLICY}).",
            difficulty.reason,
        );
        Ok(HostedChoice {
            model: model.clone(),
            retry,
            acp_fallback: None,
            note,
        })
    }
}

fn hosted_config<'a>(registry: &'a ModelRegistry, id: &ModelId) -> Result<&'a ModelConfig, String> {
    registry
        .get(id)
        .filter(|model| {
            !matches!(
                model.id.0.as_str(),
                HOSTED_AUTO_MODEL_ID | HOSTED_CRITIQUE_MODEL_ID
            ) && is_hosted_auto_route(model)
        })
        .ok_or_else(|| {
            format!("Hosted Auto model `{id}` must name a configured native hosted endpoint")
        })
}

async fn first_ready<'a>(
    registry: &ModelRegistry,
    ids: &'a [ModelId],
) -> Result<&'a ModelId, String> {
    let mut failures = Vec::new();
    for id in ids {
        match registry.check_model(id).await {
            Ok(()) => return Ok(id),
            Err(error) => failures.push(format!("`{id}`: {error}")),
        }
    }
    Err(failures.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(id: &str, base_url: &str, name: &str) -> ModelConfig {
        ModelConfig {
            id: ModelId(id.into()),
            provider: "openai-compatible".into(),
            base_url: base_url.into(),
            model: name.into(),
            api_key_env: String::new(),
            provider_id: None,
            context_tokens: None,
        }
    }

    #[test]
    fn hosted_auto_requires_distinct_validated_routes_before_preflight() {
        let config: HostedAutoConfig =
            toml::from_str("primary = 'fast'\nstronger = 'strong'").unwrap();
        let primary = model("fast", "https://api.openai.com/v1", "gpt-fast");
        let stronger = model("strong", "https://api.openai.com/v1", "gpt-strong");
        let valid = ModelRegistry::new([primary.clone(), stronger.clone()]);
        assert!(config.validate_routes(&valid).is_ok());

        for endpoint in [
            "http://localhost:11434/v1",
            "https://192.168.0.10/v1",
            "https://model.service.internal/v1",
            "http://127.0.0.1:8765/case/v1",
        ] {
            let registry =
                ModelRegistry::new([primary.clone(), model("strong", endpoint, "gpt-strong")]);
            assert!(config.validate_routes(&registry).is_err(), "{endpoint}");
        }
        let same = model("strong", "https://api.openai.com/v1/", "gpt-fast");
        assert!(config
            .validate_routes(&ModelRegistry::new([primary, same]))
            .is_err());
    }

    #[test]
    fn hosted_auto_accepts_ordered_cloud_tiers_with_claude_and_opencode() {
        let config: HostedAutoConfig =
            toml::from_str("primary = ['fast', 'go']\nstronger = ['claude', 'console']").unwrap();
        let mut claude = model("claude", "https://api.anthropic.com", "claude-sonnet-5");
        claude.provider_id = Some("anthropic".into());
        let mut go = model(
            "go",
            "https://opencode.ai/inference/go/openai/v1",
            "kimi-k3",
        );
        go.provider_id = Some("opencode-go".into());
        let mut console = model(
            "console",
            "https://opencode.ai/inference/anthropic",
            "claude-sonnet-5-5",
        );
        console.provider_id = Some("opencode-console-claude".into());
        let registry = ModelRegistry::new([
            model("fast", "https://api.openai.com/v1", "gpt-fast"),
            claude,
            go,
            console,
        ]);
        assert!(config.validate_routes(&registry).is_ok());
        assert_eq!(config.primary.ids()[1].0, "go");
        assert_eq!(config.stronger.ids()[0].0, "claude");
    }
}
