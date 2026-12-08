use codypendent_daemon::executor::RunLaunch;
use codypendent_protocol::{ModelId, HOSTED_AUTO_MODEL_ID, HOSTED_CRITIQUE_MODEL_ID};
use codypendent_runtime::{
    harness_profile::{hosted_critique_family, is_hosted_critique_solver},
    models::{ModelConfig, ModelRegistry},
};
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HostedCritiqueConfig {
    pub(crate) solver: ModelId,
    pub(crate) critic: ModelId,
}

pub(crate) fn is_hosted_critique(launch: &RunLaunch) -> bool {
    launch
        .model
        .as_ref()
        .is_some_and(|id| id.0 == HOSTED_CRITIQUE_MODEL_ID)
}

fn configured<'a>(registry: &'a ModelRegistry, id: &ModelId) -> Option<&'a ModelConfig> {
    if matches!(
        id.0.as_str(),
        HOSTED_AUTO_MODEL_ID | HOSTED_CRITIQUE_MODEL_ID
    ) {
        return None;
    }
    registry.get(id)
}

impl HostedCritiqueConfig {
    pub(crate) fn validate(&self, registry: &ModelRegistry) -> Result<(), String> {
        if self.solver == self.critic {
            return Err("Hosted Critique requires different solver and critic profiles".into());
        }
        if !configured(registry, &self.solver).is_some_and(is_hosted_critique_solver) {
            return Err(format!(
                "Hosted Critique solver `{}` must use hosted GPT-6.2 Sol",
                self.solver
            ));
        }
        if configured(registry, &self.critic)
            .and_then(hosted_critique_family)
            .is_none()
        {
            return Err(format!(
                "Hosted Critique critic `{}` must use a supported hosted model from a different family",
                self.critic
            ));
        }
        Ok(())
    }

    pub(crate) async fn preflight(
        &self,
        registry: &ModelRegistry,
        network: bool,
    ) -> Result<(), String> {
        self.validate(registry)?;
        let (solver, critic) = tokio::join!(
            preflight_role(registry, &self.solver, "solver", network),
            preflight_role(registry, &self.critic, "critic", network),
        );
        solver.and(critic)
    }
}

async fn preflight_role(
    registry: &ModelRegistry,
    id: &ModelId,
    role: &str,
    network: bool,
) -> Result<(), String> {
    let unavailable = |reason: &dyn std::fmt::Display| {
        format!("Hosted Critique {role} `{id}` is unavailable: {reason}")
    };
    if network {
        return registry
            .check_model(id)
            .await
            .map_err(|error| unavailable(&error));
    }
    match registry.credentials_resolvable(id).await {
        Ok(true) => Ok(()),
        Ok(false) => Err(unavailable(&"no usable credentials")),
        Err(error) => Err(unavailable(&error)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(id: &str, model: &str, endpoint: &str, provider: Option<&str>) -> ModelConfig {
        ModelConfig {
            id: ModelId(id.into()),
            provider: "openai-compatible".into(),
            model: model.into(),
            base_url: endpoint.into(),
            api_key_env: String::new(),
            provider_id: provider.map(str::to_owned),
            context_tokens: None,
        }
    }

    #[test]
    fn requires_exact_sol_and_a_known_other_hosted_family() {
        let config: HostedCritiqueConfig =
            toml::from_str("solver = 'draft'\ncritic = 'review'").unwrap();
        let solver = profile(
            "draft",
            "gpt-6.2-sol",
            "https://api.openai.com/v1",
            Some("openai"),
        );
        let critic = profile(
            "review",
            "claude-sonnet-5-5",
            "https://api.anthropic.com",
            Some("anthropic"),
        );
        assert!(config
            .validate(&ModelRegistry::new([solver.clone(), critic.clone()]))
            .is_ok());
        let wrong_solver = profile(
            "draft",
            "gpt-6-luna",
            "https://api.openai.com/v1",
            Some("openai"),
        );
        assert!(config
            .validate(&ModelRegistry::new([wrong_solver, critic]))
            .is_err());
        for wrong_critic in [
            profile(
                "review",
                "gpt-6.2-sol",
                "https://api.openai.com/v1",
                Some("openai"),
            ),
            profile(
                "review",
                "claude-sonnet-5-5",
                "https://unknown.example.com/v1",
                Some("anthropic"),
            ),
            profile(
                "review",
                "deepseek-v4.1-flash",
                "http://127.0.0.1:11434/v1",
                None,
            ),
        ] {
            assert!(config
                .validate(&ModelRegistry::new([solver.clone(), wrong_critic]))
                .is_err());
        }
    }

    #[test]
    fn admits_only_the_exact_claude_fixture_relay() {
        let model = |endpoint| {
            profile(
                "review",
                "claude-sonnet-5-5",
                endpoint,
                Some("hosted-claude-eval"),
            )
        };
        let valid = "http://127.0.0.1:49328/tui-hard2-critique/v1";
        assert_eq!(hosted_critique_family(&model(valid)), Some("Claude"));
        for endpoint in [
            "http://127.0.0.1:49328/other-hard2-critique/v1",
            "http://127.0.0.1:49328/tui-other-critique/v1",
            "http://127.0.0.1:49328/tui-hard2-pinned/v1",
            "http://localhost:49328/tui-hard2-critique/v1",
            "http://user@127.0.0.1:49328/tui-hard2-critique/v1",
            "http://127.0.0.1:49328/tui-hard2-critique/v1?extra=yes",
            "http://127.0.0.1:49328/tui-hard2-critique/v1#extra",
        ] {
            assert_eq!(hosted_critique_family(&model(endpoint)), None);
        }
        let mut authenticated = model(valid);
        authenticated.api_key_env = "FAKE_KEY".into();
        assert_eq!(hosted_critique_family(&authenticated), None);
    }
}
