use serde::Deserialize;

use crate::models::ModelConfig;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HarnessProfile {
    pub prompt: HarnessPrompt,
    pub tools: HarnessTools,
    pub meter: bool,
}

impl HarnessProfile {
    pub const HOSTED_AUTO: Self = Self {
        prompt: HarnessPrompt::Concise,
        tools: HarnessTools::OnDemand,
        meter: false,
    };

    pub(crate) fn for_model(model: &ModelConfig) -> Self {
        if is_hosted_codex(model) {
            return Self::HOSTED_AUTO;
        }
        Self::default()
    }
}

fn is_hosted_codex(config: &ModelConfig) -> bool {
    if config.provider != "openai-compatible" {
        return false;
    }
    let Ok(endpoint) = reqwest::Url::parse(&config.base_url) else {
        return false;
    };
    if !endpoint.username().is_empty() || endpoint.password().is_some() {
        return false;
    }
    match config.provider_id.as_deref() {
        None | Some("openai") => {
            is_codex_model(&config.model)
                && endpoint.scheme() == "https"
                && endpoint.host_str() == Some("api.openai.com")
                && endpoint.port_or_known_default() == Some(443)
        }
        Some("hosted-cli-eval") => is_hosted_codex_relay(config, &endpoint),
        _ => false,
    }
}

pub fn is_hosted_auto_route(config: &ModelConfig) -> bool {
    let Ok(endpoint) = reqwest::Url::parse(&config.base_url) else {
        return false;
    };
    if config.provider != "openai-compatible"
        || !endpoint.username().is_empty()
        || endpoint.password().is_some()
        || matches!(config.provider_id.as_deref(), Some("ollama" | "lmstudio"))
    {
        return false;
    }
    match config.provider_id.as_deref() {
        Some("hosted-cli-eval") => return is_hosted_codex_relay(config, &endpoint),
        Some("hosted-opencode-eval") => return is_hosted_opencode_relay(config, &endpoint),
        _ => {}
    }
    endpoint.scheme() == "https"
        && endpoint.host_str().is_some_and(|host| {
            host.trim_end_matches('.')
                .rsplit_once('.')
                .is_some_and(|(_, suffix)| {
                    suffix.bytes().all(|byte| byte.is_ascii_alphabetic())
                        && !matches!(
                            suffix,
                            "local" | "localhost" | "internal" | "test" | "invalid"
                        )
                })
        })
}

/// Exact Sol route for Hosted Critique, using the same origin checks as the
/// hosted Codex profile (including the explicitly admitted evaluation relay).
pub fn is_hosted_critique_solver(config: &ModelConfig) -> bool {
    config.model == "gpt-6.2-sol" && is_hosted_codex(config)
}

/// Identify a known non-OpenAI critic family at its hosted origin. A name
/// prefix alone never turns an arbitrary proxy or local runtime into a critic.
pub fn hosted_critique_family(config: &ModelConfig) -> Option<&'static str> {
    let endpoint = reqwest::Url::parse(&config.base_url).ok()?;
    if config.provider_id.as_deref() == Some("hosted-claude-eval") {
        return is_hosted_claude_relay(config, &endpoint).then_some("Claude");
    }
    if !is_hosted_auto_route(config) {
        return None;
    }
    if config.provider_id.as_deref() == Some("hosted-opencode-eval") {
        return Some("DeepSeek");
    }
    if endpoint.port_or_known_default() != Some(443) {
        return None;
    }
    match endpoint.host_str()? {
        "api.anthropic.com" if config.model.starts_with("claude-") => Some("Claude"),
        "api.deepseek.com" if config.model.starts_with("deepseek-") => Some("DeepSeek"),
        "generativelanguage.googleapis.com" if config.model.starts_with("gemini-") => {
            Some("Gemini")
        }
        "opencode.ai" => opencode_critique_family(config),
        _ => None,
    }
}

fn is_hosted_claude_relay(config: &ModelConfig, endpoint: &reqwest::Url) -> bool {
    let fixture = endpoint
        .path()
        .strip_prefix("/desktop-")
        .or_else(|| endpoint.path().strip_prefix("/tui-"))
        .and_then(|path| path.strip_suffix("-critique/v1"));
    config.provider == "openai-compatible"
        && config.model == "claude-sonnet-5-5"
        && config.api_key_env.is_empty()
        && endpoint.scheme() == "http"
        && endpoint.host_str() == Some("127.0.0.1")
        && endpoint.port().is_some()
        && endpoint.username().is_empty()
        && endpoint.password().is_none()
        && endpoint.query().is_none()
        && endpoint.fragment().is_none()
        && matches!(fixture, Some("simple1" | "simple2" | "hard1" | "hard2"))
}

fn opencode_critique_family(config: &ModelConfig) -> Option<&'static str> {
    let provider = config.provider_id.as_deref()?;
    if !matches!(
        provider,
        "opencode-go" | "opencode-console" | "opencode-console-claude"
    ) {
        return None;
    }
    match config.model.split('-').next()? {
        "claude" => Some("Claude"),
        "deepseek" => Some("DeepSeek"),
        "gemini" => Some("Gemini"),
        "kimi" => Some("Kimi"),
        "glm" => Some("GLM"),
        "mimo" => Some("MiMo"),
        _ => None,
    }
}

fn is_hosted_opencode_relay(config: &ModelConfig, endpoint: &reqwest::Url) -> bool {
    config.model == "deepseek-v4.1-flash-free"
        && config.api_key_env.is_empty()
        && endpoint.scheme() == "http"
        && endpoint.host_str() == Some("127.0.0.1")
        && endpoint.port().is_some()
        && endpoint.query().is_none()
        && endpoint.fragment().is_none()
        && flash_fixture_label(endpoint.path())
}

fn flash_fixture_label(path: &str) -> bool {
    let fixture = path
        .strip_prefix("/desktop-")
        .or_else(|| path.strip_prefix("/tui-"))
        .and_then(|label| label.strip_suffix("-auto-flash/v1"));
    matches!(fixture, Some("simple1" | "simple2" | "hard1" | "hard2"))
}

fn is_hosted_codex_relay(config: &ModelConfig, endpoint: &reqwest::Url) -> bool {
    let label = endpoint.path().trim_matches('/').strip_suffix("/v1");
    matches!(config.model.as_str(), "gpt-6-luna" | "gpt-6.2-sol")
        && endpoint.scheme() == "http"
        && endpoint.host_str() == Some("127.0.0.1")
        && endpoint.port().is_some()
        && label.is_some_and(|label| {
            !label.is_empty()
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        })
}

fn is_codex_model(model: &str) -> bool {
    model == "gpt-6.2-sol"
        || model == "codex"
        || model.starts_with("codex-")
        || (model.starts_with("gpt-") && model.split('-').any(|part| part == "codex"))
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HarnessProfileOverride {
    pub prompt: Option<HarnessPrompt>,
    pub tools: Option<HarnessTools>,
    pub meter: Option<bool>,
}

impl HarnessProfileOverride {
    pub(crate) fn resolve(self, default: HarnessProfile) -> HarnessProfile {
        HarnessProfile {
            prompt: self.prompt.unwrap_or(default.prompt),
            tools: self.tools.unwrap_or(default.tools),
            meter: self.meter.unwrap_or(default.meter),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HarnessPrompt {
    #[default]
    Current,
    Concise,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HarnessTools {
    #[default]
    Current,
    OnDemand,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_exact_flash_fixture_profile_admits_the_opencode_relay() {
        let mut model: ModelConfig = toml::from_str(
            r#"
id = "flash"
provider = "openai-compatible"
provider_id = "hosted-opencode-eval"
model = "deepseek-v4.1-flash-free"
base_url = "http://127.0.0.1:8078/desktop-simple2-auto-flash/v1"
"#,
        )
        .unwrap();
        assert!(is_hosted_auto_route(&model));
        assert_eq!(HarnessProfile::for_model(&model), HarnessProfile::default());
        for endpoint in [
            "http://127.0.0.1:8078/tui-simple2-auto-flash/v1?route=local",
            "http://127.0.0.1:8078/tui-simple2-auto-flash/v1#route",
            "http://127.0.0.1/tui-simple2-auto-flash/v1",
            "http://localhost:8078/tui-simple2-auto-flash/v1",
            "http://user@127.0.0.1:8078/tui-simple2-auto-flash/v1",
            "http://127.0.0.1:8078/tui-simple2-auto-luna/v1",
            "https://example.com/tui-simple2-auto-flash/v1",
        ] {
            model.base_url = endpoint.into();
            assert!(!is_hosted_auto_route(&model), "{endpoint}");
        }
        model.base_url = "http://127.0.0.1:8078/tui-hard1-auto-flash/v1".into();
        assert!(is_hosted_auto_route(&model));
        model.api_key_env = "OPENCODE_API_KEY".into();
        assert!(!is_hosted_auto_route(&model));
        model.api_key_env.clear();
        model.model = "qwen3.5:2b".into();
        assert!(!is_hosted_auto_route(&model));
    }
}
