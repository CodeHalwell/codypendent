//! codypendent-providers — the provider/auth data model, credential-provider
//! trait, and curated built-in catalog. A daemon-free, network-free leaf crate.

pub mod catalog;
pub mod credential;
pub mod model;
pub mod retry;

pub use catalog::{builtin_providers, Catalog, CatalogError};
pub use credential::{
    credential_for, CloudIamCredential, CredentialError, CredentialProvider, DelegatedToken,
    OAuthCredential, ResolvedCredential, TokenProvider, TokenRequest,
};
pub use model::{AuthMethod, Model, Protocol, Provider, ProvidersFile};

pub fn model_list_url(base_url: &str, protocol: Protocol) -> String {
    let base = base_url.trim_end_matches('/');
    match base {
        "https://opencode.ai/inference/openai/v1" | "https://opencode.ai/inference/anthropic" => {
            "https://opencode.ai/inference/v1/models".into()
        }
        "https://opencode.ai/inference/go/openai/v1" => {
            "https://opencode.ai/inference/go/v1/models".into()
        }
        _ if protocol == Protocol::Anthropic => format!("{base}/v1/models"),
        _ => format!("{base}/models"),
    }
}

pub use retry::{
    delay_ms, entropy_jitter, parse_retry_after_hint, retryable, RetryDecision, RETRY_MAX_RETRIES,
};

#[cfg(test)]
mod model_list_tests {
    use super::*;

    #[test]
    fn opencode_uses_its_plan_catalogue_for_each_inference_protocol() {
        for (provider, protocol, list) in [
            (
                "opencode-console",
                Protocol::OpenAiChat,
                "https://opencode.ai/inference/v1/models",
            ),
            (
                "opencode-console-claude",
                Protocol::Anthropic,
                "https://opencode.ai/inference/v1/models",
            ),
            (
                "opencode-go",
                Protocol::OpenAiChat,
                "https://opencode.ai/inference/go/v1/models",
            ),
        ] {
            let catalogue = Catalog::builtin();
            let route = catalogue.get(provider).expect("built-in OpenCode route");
            assert_eq!(route.protocol, protocol);
            assert_eq!(
                model_list_url(route.base_url.as_deref().unwrap(), route.protocol),
                list
            );
        }
    }
}
