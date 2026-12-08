//! Context settings for models whose native transport accepts a context size.

use std::path::Path;

use anyhow::{anyhow, bail, Context};
use codypendent_protocol::ModelId;
use codypendent_providers::{Catalog, Protocol};

use crate::models::{ModelConfig, MAX_PLAUSIBLE_CONTEXT_TOKENS};

/// Whether this profile uses the local Ollama transport with `options.num_ctx`.
/// Hosted models and external agents manage their own context settings.
pub fn local_context_editable(config: &ModelConfig) -> bool {
    config.provider == "openai-compatible"
        && is_local_ollama(
            config.provider_id.as_deref(),
            &config.base_url,
            &config.model,
        )
}

pub(crate) fn is_local_ollama(provider: Option<&str>, endpoint: &str, model: &str) -> bool {
    provider == Some("ollama")
        && !model.ends_with(":cloud")
        && reqwest::Url::parse(endpoint).is_ok_and(|url| {
            matches!(url.scheme(), "http" | "https")
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none()
                && url.host_str().is_some_and(loopback_host)
        })
}

fn loopback_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host
            .trim_matches(['[', ']'])
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// Save the exact context size for one local model in `data_dir/models.toml`.
/// The shared model-file lock protects this field against concurrent discovery.
/// All other fields, profiles, comments and configuration remain untouched.
pub fn set_local_context_tokens(
    models_path: &Path,
    id: &ModelId,
    tokens: u64,
) -> anyhow::Result<u64> {
    if tokens == 0 || tokens > MAX_PLAUSIBLE_CONTEXT_TOKENS {
        bail!("context length must be between 1 and {MAX_PLAUSIBLE_CONTEXT_TOKENS} tokens");
    }
    crate::models_file::update_model_document(models_path, |document, configs| {
        let config = unique_config(configs, id)?;
        validate_context(models_path, config, tokens)?;
        let tables = document
            .get_mut("model")
            .and_then(toml_edit::Item::as_array_of_tables_mut)
            .ok_or_else(|| anyhow!("models.toml has no model profiles"))?;
        let table = tables
            .iter_mut()
            .find(|table| table.get("id").and_then(toml_edit::Item::as_str) == Some(&id.0))
            .ok_or_else(|| anyhow!("model '{}' was not found", id.0))?;
        set_context_value(table, tokens);
        Ok(tokens)
    })
}

fn set_context_value(table: &mut toml_edit::Table, tokens: u64) {
    let mut value = toml_edit::Value::from(tokens as i64);
    if let Some(previous) = table.get_mut("context_tokens") {
        if let Some(previous_value) = previous.as_value() {
            *value.decor_mut() = previous_value.decor().clone();
        }
        *previous = toml_edit::Item::Value(value);
    } else {
        table.insert("context_tokens", toml_edit::Item::Value(value));
    }
}

fn unique_config<'a>(configs: &'a [ModelConfig], id: &ModelId) -> anyhow::Result<&'a ModelConfig> {
    let mut matches = configs.iter().filter(|config| &config.id == id);
    let config = matches
        .next()
        .ok_or_else(|| anyhow!("model '{}' was not found", id.0))?;
    if matches.next().is_some() {
        bail!("model '{}' has duplicate profiles", id.0);
    }
    Ok(config)
}

fn validate_context(models_path: &Path, config: &ModelConfig, tokens: u64) -> anyhow::Result<()> {
    if !local_context_editable(config) {
        bail!("context length can only be set for a local Ollama model");
    }
    let parent = models_path
        .parent()
        .ok_or_else(|| anyhow!("models path has no parent directory"))?;
    let catalog = Catalog::load_with_user_overrides(&parent.join("providers.toml"))
        .context("reading provider context limits")?;
    if catalog.get("ollama").map(|provider| provider.protocol) != Some(Protocol::OpenAiChat) {
        bail!("this Ollama provider does not support the native context setting");
    }
    if let Some(ceiling) = catalog
        .model("ollama", &config.model)
        .and_then(|row| row.context_tokens)
    {
        if tokens > ceiling {
            bail!("context length exceeds this model's known limit of {ceiling} tokens");
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "model_context_tests.rs"]
mod tests;
