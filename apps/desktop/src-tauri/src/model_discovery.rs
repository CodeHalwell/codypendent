use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{bail, Context};
use codypendent_integrations::acp_client::{AcpClient, AcpSessionOptions};
use codypendent_integrations::acp_registry::{self, AcpLaunchSpec};
use codypendent_protocol::{ModelId, HOSTED_AUTO_MODEL_ID, HOSTED_CRITIQUE_MODEL_ID};
use codypendent_providers::{Catalog, Protocol, Provider};
use codypendent_runtime::auth::AuthStore;
use codypendent_runtime::models::{load_models, ModelConfig};
use codypendent_runtime::models_file::update_model_entries;
use serde::Serialize;

static DISCOVERY_CACHE: tokio::sync::Mutex<Option<CachedDiscovery>> =
    tokio::sync::Mutex::const_new(None);
const RESPONSE_LIMIT: usize = 2 * 1024 * 1024;

#[derive(Clone, Debug, Serialize)]
pub struct DetectedProvider {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub state: String,
    pub detail: String,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct ModelDiscovery {
    pub added: Vec<String>,
    pub default_model: Option<String>,
    pub detected: Vec<DetectedProvider>,
    pub warnings: Vec<String>,
    pub available_default_profiles: Vec<String>,
    #[serde(skip)]
    families: Vec<DiscoveredFamily>,
}

struct DiscoveryBatch {
    provider: DetectedProvider,
    models: Vec<ModelConfig>,
    family: Option<DiscoveredFamily>,
}

enum DiscoveryTask {
    Provider(DiscoveryBatch),
    Agents {
        specs: Vec<AcpLaunchSpec>,
        antigravity_first_use: bool,
    },
}

#[derive(Clone, Debug)]
enum DiscoveredFamily {
    Agent {
        id: String,
        selectors: Option<Vec<String>>,
    },
    Endpoint {
        provider_id: String,
        endpoint: String,
        models: Vec<String>,
        complete: bool,
    },
}

struct CachedDiscovery {
    completed: Instant,
    data_dir: PathBuf,
    repository: Option<PathBuf>,
    report: ModelDiscovery,
}

pub async fn discover_models_with_progress<F, P>(
    repository: Option<&Path>,
    mut on_progress: F,
) -> anyhow::Result<ModelDiscovery>
where
    F: FnMut(ModelDiscovery) -> P,
    P: std::future::Future<Output = anyhow::Result<()>>,
{
    let requested = Instant::now();
    let data_dir = super::data_dir()?;
    let mut cache = DISCOVERY_CACHE.lock().await;
    if let Some(previous) = &*cache {
        if previous.completed >= requested
            && previous.data_dir == data_dir
            && previous.repository.as_deref() == repository
        {
            return Ok(previous.report.clone());
        }
    }
    let report = discover_models_in(&data_dir, repository, &mut on_progress).await?;
    *cache = Some(CachedDiscovery {
        completed: Instant::now(),
        data_dir,
        repository: repository.map(Path::to_path_buf),
        report: report.clone(),
    });
    Ok(report)
}

async fn discover_models_in<F, P>(
    data_dir: &Path,
    repository: Option<&Path>,
    on_progress: &mut F,
) -> anyhow::Result<ModelDiscovery>
where
    F: FnMut(ModelDiscovery) -> P,
    P: std::future::Future<Output = anyhow::Result<()>>,
{
    let catalog = Catalog::load_with_user_overrides(&super::providers_path(data_dir))?;
    let auth = AuthStore::load(data_dir)?;
    let models_path = super::models_path(data_dir);
    if models_path.exists() {
        load_models(&models_path)?;
    }
    let temporary = tempfile::tempdir().context("creating an agent discovery workspace")?;
    let repository = repository.unwrap_or(temporary.path()).to_path_buf();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(3))
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()?;
    let hosted_client = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let store = acp_registry::AcpRegistryStore::new(data_dir);
    let mut tasks = tokio::task::JoinSet::new();
    tasks.spawn(async move {
        Ok(tokio::task::spawn_blocking(move || {
            agent_discovery_plan(
                store.installed_agent_specs(),
                store.can_prepare_launch("antigravity-acp"),
            )
        })
        .await?)
    });
    for provider in catalog.providers().filter(|provider| provider.local) {
        if provider.base_url.as_deref().is_some_and(loopback_endpoint)
            && super::provider_runtime_supported(provider)
            && !super::provider_requires_key(provider)
        {
            spawn_provider(
                &mut tasks,
                discover_endpoint(provider.clone(), client.clone()),
            );
        }
    }
    for provider in catalog.providers().filter(|provider| {
        !provider.local
            && super::provider_runtime_supported(provider)
            && super::provider_requires_key(provider)
            && super::provider_has_resolvable_key(
                &provider.id,
                &auth,
                &super::provider_key_envs(provider),
            )
    }) {
        let key = auth
            .get(&super::provider_auth_id(&provider.id))
            .filter(|key| !key.trim().is_empty())
            .map(str::to_owned)
            .or_else(|| {
                super::provider_env_in_use(provider).and_then(|name| std::env::var(name).ok())
            });
        if let Some(key) = key {
            spawn_provider(
                &mut tasks,
                discover_hosted(provider.clone(), hosted_client.clone(), key),
            );
        }
    }
    collect_discovery(&models_path, &repository, tasks, on_progress).await
}

fn spawn_provider(
    tasks: &mut tokio::task::JoinSet<anyhow::Result<DiscoveryTask>>,
    task: impl std::future::Future<Output = DiscoveryBatch> + Send + 'static,
) {
    tasks.spawn(async move { Ok(DiscoveryTask::Provider(task.await)) });
}

#[derive(Clone, Default)]
struct PendingDiscovery {
    models: Vec<ModelConfig>,
    families: Vec<DiscoveredFamily>,
}

impl PendingDiscovery {
    async fn persist(
        &mut self,
        path: &Path,
        batch: DiscoveryBatch,
        report: &mut ModelDiscovery,
    ) -> anyhow::Result<()> {
        report.detected.push(batch.provider);
        self.models.extend(batch.models);
        self.families.extend(batch.family);
        if self.models.is_empty() && !path.exists() {
            report.available_default_profiles.clear();
            report.default_model = None;
        } else {
            let path = path.to_path_buf();
            let pending = self.clone();
            let defaults = report.available_default_profiles.clone();
            let (added, default, available) = tokio::task::spawn_blocking(move || {
                persist_candidates(&path, pending.models, &pending.families, defaults)
            })
            .await??;
            report.added.extend(added);
            report.default_model = default;
            report.available_default_profiles = available;
        }
        // Only retry failed writes. Replaying a saved batch can undo a manual removal.
        self.models.clear();
        report.families.append(&mut self.families);
        Ok(())
    }
}

async fn collect_discovery<F, P>(
    models_path: &Path,
    repository: &Path,
    mut tasks: tokio::task::JoinSet<anyhow::Result<DiscoveryTask>>,
    on_progress: &mut F,
) -> anyhow::Result<ModelDiscovery>
where
    F: FnMut(ModelDiscovery) -> P,
    P: std::future::Future<Output = anyhow::Result<()>>,
{
    let mut report = ModelDiscovery::default();
    let mut pending = PendingDiscovery::default();
    while let Some(result) = tasks.join_next().await {
        match result {
            Ok(Ok(DiscoveryTask::Agents {
                specs,
                antigravity_first_use,
            })) => {
                if antigravity_first_use {
                    spawn_provider(&mut tasks, async { antigravity_first_use_batch() });
                }
                for spec in specs {
                    spawn_provider(&mut tasks, discover_agent(spec, repository.to_path_buf()));
                }
            }
            Ok(Ok(DiscoveryTask::Provider(batch))) => {
                if let Err(error) = pending.persist(models_path, batch, &mut report).await {
                    report
                        .warnings
                        .push(format!("Persisting the discovered models failed: {error}"));
                }
                if let Err(error) = on_progress(report.clone()).await {
                    report
                        .warnings
                        .push(format!("Applying the discovery default failed: {error}"));
                }
            }
            Ok(Err(error)) => report
                .warnings
                .push(format!("A provider scan could not finish: {error}")),
            Err(error) => report
                .warnings
                .push(format!("A provider scan could not finish: {error}")),
        }
    }
    report.detected.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(report)
}

fn loopback_endpoint(endpoint: &str) -> bool {
    reqwest::Url::parse(endpoint).is_ok_and(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
            && url.host_str().is_some_and(|host| {
                host == "localhost"
                    || host
                        .trim_matches(['[', ']'])
                        .parse::<std::net::IpAddr>()
                        .is_ok_and(|ip| ip.is_loopback())
            })
    })
}

fn chat_model(id: &str) -> bool {
    let id = id.to_ascii_lowercase();
    !id.is_empty()
        && id.len() <= 256
        && !id.contains(['\n', '\r', '\0'])
        && ![
            "embedding",
            "embed-",
            "-embed",
            "rerank",
            "whisper",
            "transcribe",
            "speech",
            "tts",
            "dall-e",
            "image-generation",
            "moderation",
        ]
        .iter()
        .any(|term| id.contains(term))
}

fn same_model(a: &ModelConfig, b: &ModelConfig) -> bool {
    a.provider == b.provider
        && a.base_url.trim_end_matches('/') == b.base_url.trim_end_matches('/')
        && a.model == b.model
}

fn reconcile_family(current: &mut Vec<ModelConfig>, family: &DiscoveredFamily) {
    match family {
        DiscoveredFamily::Endpoint {
            provider_id,
            models,
            complete: true,
            ..
        } => {
            current.retain(|row| {
                row.provider_id.as_deref() != Some(provider_id)
                    || row.id.0 != format!("{provider_id}/{}", row.model)
                    || models.contains(&row.model)
            });
        }
        DiscoveredFamily::Agent {
            id,
            selectors: Some(_),
        } => {
            let base = format!("acp/{id}");
            for row in current {
                if row.provider != "acp"
                    || (row.id.0 != base && !row.id.0.starts_with(&format!("{base}#")))
                    || acp_registry::agent_id_from_coordinate(&row.model) != *id
                {
                    continue;
                }
                let selected =
                    acp_registry::agent_model_from_coordinate(&row.model).map(str::to_owned);
                row.model = selected.map_or_else(|| id.clone(), |model| format!("{id}#{model}"));
            }
        }
        DiscoveredFamily::Agent {
            selectors: None, ..
        }
        | DiscoveredFamily::Endpoint { .. } => {}
    }
}

fn merge_candidate(
    current: &mut Vec<ModelConfig>,
    candidate: ModelConfig,
    added: &mut Vec<String>,
) -> Option<String> {
    if candidate.provider == "acp" {
        if let Some(existing) = current.iter_mut().find(|row| row.id == candidate.id) {
            if existing.provider != "acp"
                || acp_registry::agent_id_from_coordinate(&existing.model)
                    != acp_registry::agent_id_from_coordinate(&candidate.model)
                || acp_registry::agent_model_from_coordinate(&existing.model)
                    != acp_registry::agent_model_from_coordinate(&candidate.model)
            {
                return None;
            }
            existing.model = candidate.model;
            return Some(candidate.id.0);
        }
    } else if let Some(existing) = current.iter().find(|row| same_model(row, &candidate)) {
        return Some(existing.id.0.clone());
    } else if current.iter().any(|row| row.id == candidate.id) {
        return None;
    }
    let id = candidate.id.0.clone();
    added.push(id.clone());
    current.push(candidate);
    Some(id)
}

fn persist_candidates(
    path: &Path,
    candidates: Vec<ModelConfig>,
    families: &[DiscoveredFamily],
    mut defaults: Vec<String>,
) -> anyhow::Result<(Vec<String>, Option<String>, Vec<String>)> {
    update_model_entries(path, |current| {
        let mut added = Vec::new();
        for family in families {
            reconcile_family(current, family);
        }
        defaults.retain(|id| current.iter().any(|row| row.id.0 == *id));
        for candidate in candidates {
            let unverified = candidate.provider == "acp"
                && families.iter().any(|family| {
                    matches!(family, DiscoveredFamily::Agent { id, selectors: None }
                    if *id == acp_registry::agent_id_from_coordinate(&candidate.model))
                });
            // First-use and timed-out agents can offer a missing default, but
            // have no evidence for changing existing version or model pins.
            if unverified && current.iter().any(|row| row.id == candidate.id) {
                continue;
            }
            let eligible = candidate.provider != "acp"
                || (!unverified
                    && acp_registry::agent_model_from_coordinate(&candidate.model).is_none());
            if let Some(id) = merge_candidate(current, candidate, &mut added) {
                if eligible && !defaults.contains(&id) {
                    defaults.push(id);
                }
            }
        }
        Ok((added, defaults.first().cloned(), defaults))
    })
}

pub fn reconcile_discovery_default(
    report: &ModelDiscovery,
    pinned: Option<&ModelId>,
    prefer_available: bool,
) -> anyhow::Result<Option<ModelId>> {
    let path = super::models_path(&super::data_dir()?);
    let configured = if path.exists() {
        load_models(&path)?
    } else {
        Vec::new()
    };
    Ok(select_default(report, pinned, &configured, prefer_available).map(ModelId))
}

fn select_default(
    report: &ModelDiscovery,
    pinned: Option<&ModelId>,
    configured: &[ModelConfig],
    prefer_available: bool,
) -> Option<String> {
    if let Some(id) = pinned {
        if id.0.starts_with("acp/")
            || matches!(
                id.0.as_str(),
                HOSTED_AUTO_MODEL_ID | HOSTED_CRITIQUE_MODEL_ID
            )
            || configured
                .iter()
                .any(|row| row.id == *id && row.provider == "acp")
        {
            return Some(id.0.clone());
        }
    }
    if prefer_available
        && !report.available_default_profiles.is_empty()
        && pinned.is_some_and(|pinned| unavailable_preference(report, pinned, configured))
    {
        report.default_model.clone()
    } else {
        reconcile_default(report, pinned, configured)
    }
}

fn unavailable_preference(
    report: &ModelDiscovery,
    pinned: &ModelId,
    configured: &[ModelConfig],
) -> bool {
    let Some(current) = configured.iter().find(|row| row.id == *pinned) else {
        return false;
    };
    report.detected.iter().any(|provider| {
        provider.state == "unavailable"
            && current.provider_id.as_deref() == Some(provider.id.as_str())
    })
}

fn reconcile_default(
    report: &ModelDiscovery,
    pinned: Option<&ModelId>,
    configured: &[ModelConfig],
) -> Option<String> {
    let Some(pinned) = pinned else {
        return report.default_model.clone();
    };
    let current = configured.iter().find(|row| row.id == *pinned);
    for family in &report.families {
        match family {
            DiscoveredFamily::Agent { .. } => continue,
            DiscoveredFamily::Endpoint {
                provider_id,
                endpoint,
                models,
                complete,
            } => {
                let belongs = current.map_or_else(
                    || pinned.0.starts_with(&format!("{provider_id}/")),
                    |current| {
                        current.provider_id.as_deref() == Some(provider_id)
                            || current.base_url.trim_end_matches('/')
                                == endpoint.trim_end_matches('/')
                    },
                );
                if !belongs {
                    continue;
                }
                if current.is_some_and(|current| !complete || models.contains(&current.model)) {
                    return Some(pinned.0.clone());
                }
                return report
                    .available_default_profiles
                    .iter()
                    .find(|id| {
                        configured.iter().any(|row| {
                            row.id.0 == **id && row.provider_id.as_deref() == Some(provider_id)
                        })
                    })
                    .cloned()
                    .or_else(|| report.default_model.clone());
            }
        }
    }
    current
        .map(|_| pinned.0.clone())
        .or_else(|| report.default_model.clone())
}

struct EndpointModels {
    models: Vec<String>,
    complete: bool,
}

async fn endpoint_models(
    client: &reqwest::Client,
    endpoint: &str,
) -> anyhow::Result<EndpointModels> {
    listed_models(client.get(format!("{}/models", endpoint.trim_end_matches('/')))).await
}

async fn response_json(mut response: reqwest::Response) -> anyhow::Result<serde_json::Value> {
    if response
        .content_length()
        .is_some_and(|size| size > RESPONSE_LIMIT as u64)
    {
        bail!("model list exceeded the discovery limit");
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if bytes.len().saturating_add(chunk.len()) > RESPONSE_LIMIT {
            bail!("model list exceeded the discovery limit");
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(serde_json::from_slice(&bytes)?)
}

async fn listed_models(request: reqwest::RequestBuilder) -> anyhow::Result<EndpointModels> {
    let response = request.send().await.map_err(reqwest::Error::without_url)?;
    let response = response
        .error_for_status()
        .map_err(reqwest::Error::without_url)?;
    let value = response_json(response).await?;
    let rows = value
        .get("data")
        .or_else(|| value.get("models"))
        .and_then(serde_json::Value::as_array)
        .context("endpoint did not return a model list")?;
    let complete = rows.len() <= 256
        && value.get("has_more").and_then(serde_json::Value::as_bool) != Some(true)
        && ["next_page_token", "nextPageToken", "next_cursor"]
            .iter()
            .all(|key| {
                value
                    .get(key)
                    .is_none_or(|value| value.is_null() || value.as_str() == Some(""))
            });
    Ok(EndpointModels {
        complete,
        models: rows
            .iter()
            .take(256)
            .filter_map(|row| row.get("id").or_else(|| row.get("name"))?.as_str())
            .map(|id| id.strip_prefix("models/").unwrap_or(id))
            .filter(|id| chat_model(id))
            .map(ToOwned::to_owned)
            .collect(),
    })
}

async fn filter_ollama_chat_models(
    client: &reqwest::Client,
    endpoint: &str,
    models: Vec<String>,
) -> Vec<String> {
    let Ok(mut url) = reqwest::Url::parse(endpoint) else {
        return models;
    };
    let path = url
        .path()
        .trim_end_matches('/')
        .strip_suffix("/v1")
        .unwrap_or(url.path().trim_end_matches('/'));
    let path = format!("{path}/api/show");
    url.set_path(&path);
    let semaphore = std::sync::Arc::new(tokio::sync::Semaphore::new(4));
    let mut requests = tokio::task::JoinSet::new();
    for model in &models {
        let (client, url, model, semaphore) = (
            client.clone(),
            url.clone(),
            model.clone(),
            semaphore.clone(),
        );
        requests.spawn(async move {
            let _permit = semaphore.acquire().await.ok()?;
            let response = client
                .post(url)
                .json(&serde_json::json!({"model": model}))
                .timeout(Duration::from_secs(2))
                .send()
                .await
                .ok()?;
            if matches!(response.status().as_u16(), 404 | 410) {
                return Some(model);
            }
            let metadata = response_json(response.error_for_status().ok()?)
                .await
                .ok()?;
            let capabilities = metadata.get("capabilities")?.as_array()?;
            (!capabilities
                .iter()
                .any(|capability| matches!(capability.as_str(), Some("completion" | "chat"))))
            .then_some(model)
        });
    }
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    let mut unsupported = Vec::new();
    while let Ok(Some(result)) = tokio::time::timeout_at(deadline, requests.join_next()).await {
        if let Ok(Some(model)) = result {
            unsupported.push(model);
        }
    }
    models
        .into_iter()
        .filter(|model| !unsupported.contains(model))
        .collect()
}

async fn discover_endpoint(provider: Provider, client: reqwest::Client) -> DiscoveryBatch {
    let endpoint = provider.base_url.as_deref().unwrap_or_default();
    let (models, state, detail, complete) = match endpoint_models(&client, endpoint).await {
        Ok(listing) => {
            let complete = listing.complete;
            let names = if provider.id == "ollama" {
                filter_ollama_chat_models(&client, endpoint, listing.models).await
            } else {
                listing.models
            };
            let state = if names.is_empty() { "empty" } else { "listed" };
            let detail = format!(
                "{} installed models available on this computer.",
                names.len()
            );
            let models = names
                .into_iter()
                .map(|model| ModelConfig {
                    id: ModelId(format!("{}/{}", provider.id, model)),
                    provider: "openai-compatible".into(),
                    base_url: super::normalize_base_url(endpoint),
                    model,
                    api_key_env: String::new(),
                    provider_id: Some(provider.id.clone()),
                    context_tokens: None,
                })
                .collect();
            (models, state, detail, complete)
        }
        Err(error) => (
            Vec::new(),
            "unavailable",
            format!("Could not connect to {}: {error}", provider.name),
            false,
        ),
    };
    let family = (state != "unavailable").then(|| DiscoveredFamily::Endpoint {
        provider_id: provider.id.clone(),
        endpoint: super::normalize_base_url(endpoint),
        models: models
            .iter()
            .map(|model: &ModelConfig| model.model.clone())
            .collect(),
        complete,
    });
    DiscoveryBatch {
        provider: DetectedProvider {
            id: provider.id,
            name: provider.name,
            kind: "local".into(),
            state: state.into(),
            detail,
        },
        models,
        family,
    }
}

async fn discover_hosted(
    provider: Provider,
    client: reqwest::Client,
    key: String,
) -> DiscoveryBatch {
    let endpoint = provider.base_url.as_deref().unwrap_or_default();
    let mut request = client.get(codypendent_providers::model_list_url(
        endpoint,
        provider.protocol,
    ));
    if let Some(codypendent_providers::AuthMethod::ApiKey { header, prefix, .. }) =
        provider.auth.first()
    {
        request = request.header(header.as_str(), format!("{prefix}{key}"));
    }
    if provider.protocol == Protocol::Anthropic {
        request = request.header("anthropic-version", "2023-06-01");
    }
    let (models, state, detail, family) = match listed_models(request).await {
        Ok(listing) => {
            let names = listing.models;
            let detail = format!("{} models listed for your existing sign-in.", names.len());
            let family = Some(DiscoveredFamily::Endpoint {
                provider_id: provider.id.clone(),
                endpoint: super::normalize_base_url(endpoint),
                models: names.clone(),
                complete: listing.complete,
            });
            let state = if names.is_empty() { "empty" } else { "listed" };
            let models = names
                .into_iter()
                .map(|model| ModelConfig {
                    id: ModelId(format!("{}/{}", provider.id, model)),
                    provider: "openai-compatible".into(),
                    base_url: super::normalize_base_url(endpoint),
                    model,
                    api_key_env: super::provider_env_in_use(&provider).unwrap_or_default(),
                    provider_id: Some(provider.id.clone()),
                    context_tokens: None,
                })
                .collect();
            (models, state, detail, family)
        }
        Err(error) => (
            Vec::new(),
            "unavailable",
            format!(
                "Existing credentials found, but {} could not list your models: {error}",
                provider.name
            ),
            None,
        ),
    };
    DiscoveryBatch {
        provider: DetectedProvider {
            id: provider.id,
            name: provider.name,
            kind: "hosted".into(),
            state: state.into(),
            detail,
        },
        models,
        family,
    }
}

/// Avoid launching the obsolete Gemini CLI during passive scans when the
/// official Google agent is available. Explicit Gemini CLI pins stay distinct.
fn agent_discovery_plan(
    mut specs: Vec<AcpLaunchSpec>,
    can_prepare_antigravity: bool,
) -> DiscoveryTask {
    let installed = specs
        .iter()
        .any(|spec| spec.registry_id == "antigravity-acp");
    if installed || can_prepare_antigravity {
        specs.retain(|spec| acp_registry::canonical_agent_id(&spec.registry_id) != "gemini");
    }
    DiscoveryTask::Agents {
        specs,
        antigravity_first_use: can_prepare_antigravity && !installed,
    }
}

fn agent_profile(id: &str, selector: Option<&str>) -> ModelConfig {
    let coordinate = acp_registry::agent_id_from_coordinate(id);
    let suffix = selector
        .map(|model| format!("#{model}"))
        .unwrap_or_default();
    ModelConfig {
        id: ModelId(format!("acp/{id}{suffix}")),
        provider: "acp".into(),
        base_url: String::new(),
        model: format!("{coordinate}{suffix}"),
        api_key_env: String::new(),
        context_tokens: None,
        provider_id: None,
    }
}

/// Expose the default for explicit use without installing anything, guessing
/// selectors, or counting a CLI on PATH as a successful sign-in.
fn antigravity_first_use_batch() -> DiscoveryBatch {
    let id = "antigravity-acp";
    DiscoveryBatch {
        provider: DetectedProvider {
            id: id.into(),
            name: "Google Antigravity (Gemini)".into(),
            kind: "agent".into(),
            state: "available".into(),
            detail: "Antigravity CLI detected. The official ACP companion installs on first use. Sign-in has not been checked.".into(),
        },
        models: vec![agent_profile(id, None)],
        family: Some(DiscoveredFamily::Agent { id: id.into(), selectors: None }),
    }
}

fn agent_discovery_timeout(agent: &str) -> Duration {
    match acp_registry::canonical_agent_id(agent).as_str() {
        "claude-acp" | "gemini" | "antigravity-acp" => Duration::from_secs(45),
        _ => Duration::from_secs(8),
    }
}

async fn discover_agent(mut spec: AcpLaunchSpec, repository: PathBuf) -> DiscoveryBatch {
    spec.env.insert("CI".into(), "true".into());
    spec.env.insert("NO_COLOR".into(), "1".into());
    let result = tokio::time::timeout(agent_discovery_timeout(&spec.registry_id), AcpClient::spawn_with(
        &spec.command.to_string_lossy(),
        &spec.args,
        &spec.env,
        &repository.to_string_lossy(),
        AcpSessionOptions::for_agent(&spec),
    )).await.unwrap_or_else(|_| Err(codypendent_integrations::acp_client::AcpClientError::Handshake("Background discovery timed out; the next task retries with this agent's existing sign-in.".into())));
    let result = match result {
        Ok(mut client) => client.shutdown().await.map(|()| client),
        Err(error) => Err(error),
    };
    agent_discovery_batch(spec, result)
}

fn agent_discovery_batch(
    spec: AcpLaunchSpec,
    result: Result<AcpClient, codypendent_integrations::acp_client::AcpClientError>,
) -> DiscoveryBatch {
    let (models, state, detail, selectors) = match result {
        Ok(client) => {
            let discovered: Vec<_> = client
                .discovered_models()
                .into_iter()
                .filter(|model| chat_model(&model.id))
                .map(|model| model.id)
                .collect();
            let mut models = vec![agent_profile(&spec.registry_id, None)];
            models.extend(
                discovered
                    .iter()
                    .map(|selector| agent_profile(&spec.registry_id, Some(selector))),
            );
            (
                models,
                "connected",
                "Installed agent connected. New tasks can use its default model and existing sign-in.".to_string(),
                Some(discovered),
            )
        }
        Err(error) => (
            vec![agent_profile(&spec.registry_id, None)],
            "unavailable",
            format!("Installed agent {} could not connect: {error}", spec.name),
            None,
        ),
    };
    let family = Some(DiscoveredFamily::Agent {
        id: spec.registry_id.clone(),
        selectors,
    });
    DiscoveryBatch {
        provider: DetectedProvider {
            name: match spec.registry_id.as_str() {
                "antigravity-acp" => "Google Antigravity (Gemini)".into(),
                "gemini" | "gemini-cli" => "Google Gemini CLI (legacy)".into(),
                _ => spec.name,
            },
            id: spec.registry_id,
            kind: "agent".into(),
            state: state.into(),
            detail,
        },
        models,
        family,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model_preference(model: &ModelConfig) -> (u8, u8, u8, String) {
        let local = loopback_endpoint(&model.base_url);
        let rank = if model.provider == "acp" {
            0
        } else if local {
            1
        } else {
            2
        };
        let name = model.model.to_lowercase();
        let coding = !["sonnet", "codex", "coder", "code", "flash", "mini"]
            .iter()
            .any(|term| name.contains(term));
        let selected = model.provider == "acp"
            && acp_registry::agent_model_from_coordinate(&model.model).is_some();
        (
            rank,
            u8::from(selected),
            u8::from(coding),
            model.id.0.clone(),
        )
    }

    fn endpoint_batch(id: &str) -> DiscoveryBatch {
        let model = config(&format!("{id}/chat"), &format!("{id}-chat"));
        DiscoveryBatch {
            provider: DetectedProvider {
                id: id.into(),
                name: id.into(),
                kind: "local".into(),
                state: "listed".into(),
                detail: "One test model".into(),
            },
            models: vec![model],
            family: None,
        }
    }

    #[tokio::test]
    async fn fast_provider_is_persisted_before_slow_provider_finishes() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("models.toml");
        let slow_gate = std::sync::Arc::new(tokio::sync::Notify::new());
        let slow = slow_gate.clone();
        let mut tasks = tokio::task::JoinSet::new();
        spawn_provider(&mut tasks, async { endpoint_batch("fast") });
        spawn_provider(&mut tasks, async move {
            slow.notified().await;
            endpoint_batch("slow")
        });
        let mut snapshots = Vec::new();
        let report = collect_discovery(
            &path,
            directory.path(),
            tasks,
            &mut |report: ModelDiscovery| {
                let saved = load_models(&path).unwrap();
                snapshots.push(saved.iter().map(|row| row.id.0.clone()).collect::<Vec<_>>());
                assert!(saved.iter().any(|row| row.id.0 == "fast/chat"));
                assert_eq!(saved.len(), report.detected.len());
                slow_gate.notify_one();
                async { Ok(()) }
            },
        )
        .await
        .unwrap();
        assert_eq!(snapshots[0], ["fast/chat"]);
        assert_eq!(snapshots[1].len(), 2);
        assert_eq!(report.added, ["fast/chat", "slow/chat"]);
        assert_eq!(report.available_default_profiles.len(), 2);
    }

    #[tokio::test]
    async fn later_provider_does_not_restore_a_removed_model_or_its_default() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("models.toml");
        let mut report = ModelDiscovery::default();
        let mut pending = PendingDiscovery::default();
        pending
            .persist(&path, endpoint_batch("fast"), &mut report)
            .await
            .unwrap();
        assert_eq!(report.default_model.as_deref(), Some("fast/chat"));
        codypendent_runtime::models_file::write_model_entries(&path, &[]).unwrap();
        pending
            .persist(&path, endpoint_batch("slow"), &mut report)
            .await
            .unwrap();
        let saved = load_models(&path).unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].id.0, "slow/chat");
        assert_eq!(report.available_default_profiles, ["slow/chat"]);
        assert_eq!(report.default_model.as_deref(), Some("slow/chat"));
    }

    #[tokio::test]
    async fn persistence_retries_only_unsaved_providers() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("models.toml");
        let mut report = ModelDiscovery::default();
        let mut pending = PendingDiscovery::default();
        assert!(pending
            .persist(directory.path(), endpoint_batch("fast"), &mut report)
            .await
            .is_err());
        pending
            .persist(&path, endpoint_batch("slow"), &mut report)
            .await
            .unwrap();
        assert_eq!(
            report.available_default_profiles,
            ["fast/chat", "slow/chat"]
        );
        assert_eq!(load_models(&path).unwrap().len(), 2);
    }

    #[tokio::test]
    async fn local_models_do_not_wait_for_installed_agent_enumeration() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("models.toml");
        let gate = std::sync::Arc::new(tokio::sync::Notify::new());
        let enumeration = gate.clone();
        let mut tasks = tokio::task::JoinSet::new();
        tasks.spawn(async move {
            enumeration.notified().await;
            Ok(agent_discovery_plan(Vec::new(), false))
        });
        spawn_provider(&mut tasks, async { endpoint_batch("fast") });
        let report = collect_discovery(&path, directory.path(), tasks, &mut |_| {
            assert_eq!(load_models(&path).unwrap()[0].id.0, "fast/chat");
            gate.notify_one();
            async { Ok(()) }
        })
        .await
        .unwrap();
        assert_eq!(report.added, ["fast/chat"]);
    }

    #[tokio::test]
    async fn preference_update_failure_becomes_a_warning_and_keeps_scanning() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("models.toml");
        let gate = std::sync::Arc::new(tokio::sync::Notify::new());
        let slow = gate.clone();
        let mut tasks = tokio::task::JoinSet::new();
        spawn_provider(&mut tasks, async { endpoint_batch("fast") });
        spawn_provider(&mut tasks, async move {
            slow.notified().await;
            endpoint_batch("slow")
        });
        let mut callbacks = 0;
        let report = collect_discovery(&path, directory.path(), tasks, &mut |_| {
            callbacks += 1;
            gate.notify_one();
            async { anyhow::bail!("Could not save the default preference") }
        })
        .await
        .unwrap();
        assert_eq!(
            callbacks, 2,
            "the scan continues after a default-apply failure"
        );
        assert_eq!(load_models(&path).unwrap().len(), 2);
        assert!(
            report
                .warnings
                .iter()
                .any(|warning| warning.contains("default preference")),
            "the failure is surfaced as a warning: {:?}",
            report.warnings
        );
    }

    #[tokio::test]
    async fn persistence_failure_becomes_a_warning_and_keeps_scanning() {
        let directory = tempfile::tempdir().unwrap();
        let mut tasks = tokio::task::JoinSet::new();
        spawn_provider(&mut tasks, async { endpoint_batch("fast") });
        let mut published = 0;
        // `models.toml` is the DIRECTORY itself, so every persist fails.
        let report = collect_discovery(directory.path(), directory.path(), tasks, &mut |_| {
            published += 1;
            async { Ok(()) }
        })
        .await
        .unwrap();
        assert_eq!(published, 1, "progress still publishes with the warning");
        assert!(
            report
                .warnings
                .iter()
                .any(|warning| warning.contains("Persisting the discovered models failed")),
            "the persist failure is surfaced: {:?}",
            report.warnings
        );
        assert!(!report.detected.is_empty(), "the scan result survives");
    }

    #[test]
    fn metadata_deadlines_allow_known_slow_agents_without_delaying_other_families() {
        for agent in [
            "claude-acp",
            "claude-code",
            "claude",
            "gemini",
            "gemini-cli",
            "antigravity-acp",
            "agy",
        ] {
            assert_eq!(agent_discovery_timeout(agent), Duration::from_secs(45));
        }
        for agent in ["codex-acp", "copilot", "opencode", "custom-claude-server"] {
            assert_eq!(agent_discovery_timeout(agent), Duration::from_secs(8));
        }
    }

    fn config(id: &str, model: &str) -> ModelConfig {
        ModelConfig {
            id: ModelId(id.into()),
            provider: "openai-compatible".into(),
            base_url: "http://localhost:11434/v1".into(),
            model: model.into(),
            api_key_env: "EXISTING_KEY".into(),
            context_tokens: Some(32000),
            provider_id: Some("ollama".into()),
        }
    }

    #[test]
    fn discovered_models_preserve_existing_names_credentials_and_other_settings() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("models.toml");
        std::fs::write(&path, "# keep this\n[speech]\nvoice = 'my-voice'\n").unwrap();
        let existing = config("my-model", "coder:latest");
        codypendent_runtime::models_file::write_model_entries(
            &path,
            std::slice::from_ref(&existing),
        )
        .unwrap();
        let candidates = vec![
            config("ollama/coder", "coder:latest"),
            config("new-model", "chat:latest"),
            config("my-model", "different"),
        ];
        let (added, default, _) =
            persist_candidates(&path, candidates.clone(), &[], Vec::new()).unwrap();
        assert_eq!(added, vec!["new-model"]);
        assert_eq!(default.as_deref(), Some("my-model"));
        let saved = load_models(&path).unwrap();
        assert_eq!(saved[0], existing);
        assert_eq!(saved.len(), 2);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("# keep this"));
        assert!(text.contains("voice = 'my-voice'"));
        assert!(persist_candidates(&path, candidates, &[], Vec::new())
            .unwrap()
            .0
            .is_empty());
    }

    #[test]
    fn local_discovery_validates_loopback_and_omits_non_chat_models() {
        for url in [
            "http://localhost:1234/v1",
            "http://127.0.0.1:8000/v1",
            "http://[::1]:11434/v1",
        ] {
            assert!(loopback_endpoint(url), "{url}");
        }
        for url in [
            "https://api.example.com/v1",
            "http://localhost.example.com/v1",
            "http://user:secret@localhost/v1",
            "http://localhost/v1?key=secret",
            "file:///tmp/models",
        ] {
            assert!(!loopback_endpoint(url), "{url}");
        }
        assert!(chat_model("qwen-coder:latest"));
        for model in [
            "nomic-embed-text",
            "text-embedding-3-large",
            "whisper-large-v3",
            "gemini-tts-preview",
            "invalid\nmodel",
        ] {
            assert!(!chat_model(model));
        }
    }

    #[tokio::test]
    async fn a_real_local_catalog_is_persisted_as_usable_profiles() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0_u8; 1024];
            let count = stream.read(&mut request).unwrap();
            assert!(String::from_utf8_lossy(&request[..count]).starts_with("GET /v1/models "));
            let body = r#"{"data":[{"id":"local-coder"},{"id":"nomic-embed-text"}]}"#;
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        });
        let provider: Provider = toml::from_str(&format!("id = 'local-test'\nname = 'Local test'\nprotocol = 'openai-chat'\nbase_url = 'http://{address}/v1'\nlocal = true\nauth = []")).unwrap();
        let batch = discover_endpoint(provider, reqwest::Client::new()).await;
        assert_eq!(batch.provider.state, "listed");
        assert_eq!(batch.models.len(), 1);
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("models.toml");
        let (added, default, _) = persist_candidates(&path, batch.models, &[], Vec::new()).unwrap();
        assert_eq!(added, vec!["local-test/local-coder"]);
        assert_eq!(default.as_deref(), Some("local-test/local-coder"));
        assert_eq!(load_models(&path).unwrap()[0].model, "local-coder");
        server.join().unwrap();
    }

    fn agent_config(id: &str, coordinate: &str) -> ModelConfig {
        ModelConfig {
            id: ModelId(id.into()),
            provider: "acp".into(),
            base_url: String::new(),
            model: coordinate.into(),
            api_key_env: String::new(),
            provider_id: None,
            context_tokens: Some(12345),
        }
    }

    #[test]
    fn antigravity_discovery_skips_legacy_handshakes_only_for_official_google() {
        let plan = |ids: &[&str], can_prepare| {
            let specs = ids
                .iter()
                .map(|&id| AcpLaunchSpec {
                    registry_id: id.into(),
                    name: id.into(),
                    version: "1.0".into(),
                    command: PathBuf::from(id),
                    args: vec![],
                    env: Default::default(),
                })
                .collect();
            let DiscoveryTask::Agents {
                specs,
                antigravity_first_use,
            } = agent_discovery_plan(specs, can_prepare)
            else {
                unreachable!()
            };
            (
                specs
                    .into_iter()
                    .map(|spec| spec.registry_id)
                    .collect::<Vec<_>>(),
                antigravity_first_use,
            )
        };
        for prepare in [true, false] {
            let (agents, first_use) = plan(
                &["gemini", "gemini-cli", "codex-acp", "antigravity-acp"],
                prepare,
            );
            assert_eq!(agents, ["codex-acp", "antigravity-acp"]);
            assert!(!first_use);
        }
        let (agents, first_use) = plan(&["gemini", "codex-acp"], true);
        assert_eq!(agents, ["codex-acp"]);
        assert!(first_use);
        let (agents, first_use) = plan(&["gemini", "antigravity-community"], false);
        assert_eq!(agents, ["gemini", "antigravity-community"]);
        assert!(!first_use);
    }

    #[test]
    fn antigravity_first_use_keeps_legacy_pins_and_waits_for_advertised_selectors() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("models.toml");
        let legacy = agent_config("acp/gemini#gemini-pro", "gemini@1.2.3#gemini-pro");
        codypendent_runtime::models_file::write_model_entries(&path, std::slice::from_ref(&legacy))
            .unwrap();
        let batch = antigravity_first_use_batch();
        assert_eq!(batch.provider.state, "available");
        let (added, selected, eligible) =
            persist_candidates(&path, batch.models, &[batch.family.unwrap()], Vec::new()).unwrap();
        assert_eq!(added, ["acp/antigravity-acp"]);
        assert!(selected.is_none() && eligible.is_empty());
        let selector = "gemini-pro";
        let profile = agent_profile("antigravity-acp", Some(selector));
        assert_eq!(profile.id.0, "acp/antigravity-acp#gemini-pro");
        assert_eq!(profile.model, "antigravity-acp#gemini-pro");
        let family = DiscoveredFamily::Agent {
            id: "antigravity-acp".into(),
            selectors: Some(vec![selector.into()]),
        };
        persist_candidates(&path, vec![profile.clone()], &[family], vec![]).unwrap();
        let current = load_models(&path).unwrap();
        assert!(current.contains(&legacy) && current.contains(&profile));
        assert_eq!(
            select_default(&ModelDiscovery::default(), Some(&legacy.id), &current, true),
            Some(legacy.id.0)
        );
    }

    #[test]
    fn installed_agents_refresh_versions_without_dropping_saved_selectors() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("models.toml");
        let manual = agent_config("my-pinned-copilot", "copilot@1.0.98.#auto");
        let current = vec![
            agent_config("acp/copilot", "copilot@1.0.98."),
            agent_config("acp/copilot#auto", "copilot@1.0.98.#auto"),
            agent_config("acp/copilot#retired", "copilot@1.0.98.#retired"),
            manual.clone(),
        ];
        codypendent_runtime::models_file::write_model_entries(&path, &current).unwrap();
        let families = vec![DiscoveredFamily::Agent {
            id: "copilot".into(),
            selectors: Some(vec!["auto".into()]),
        }];
        let mut candidates = vec![
            agent_config("acp/copilot#auto", "copilot#auto"),
            agent_config("acp/copilot", "copilot"),
        ];
        candidates.sort_by_key(model_preference);
        let (_, default_model, available_default_profiles) =
            persist_candidates(&path, candidates, &families, Vec::new()).unwrap();
        let configured = load_models(&path).unwrap();
        assert_eq!(default_model.as_deref(), Some("acp/copilot"));
        assert_eq!(available_default_profiles, ["acp/copilot"]);
        assert_eq!(
            configured
                .iter()
                .find(|row| row.id.0 == "acp/copilot")
                .unwrap()
                .model,
            "copilot"
        );
        assert_eq!(
            configured
                .iter()
                .find(|row| row.id.0 == "acp/copilot")
                .unwrap()
                .context_tokens,
            Some(12345)
        );
        assert!(configured
            .iter()
            .any(|row| row.id.0 == "acp/copilot#retired"));
        assert!(configured.contains(&manual));
        let report = ModelDiscovery {
            default_model,
            available_default_profiles,
            families,
            ..Default::default()
        };
        assert_eq!(
            reconcile_default(
                &report,
                Some(&ModelId("acp/copilot#retired".into())),
                &configured
            )
            .as_deref(),
            Some("acp/copilot#retired")
        );
        assert_eq!(
            reconcile_default(
                &report,
                Some(&ModelId("acp/copilot#auto".into())),
                &configured
            )
            .as_deref(),
            Some("acp/copilot#auto")
        );
        assert_eq!(
            reconcile_default(&report, Some(&manual.id), &configured).as_deref(),
            Some("my-pinned-copilot")
        );
    }

    #[test]
    fn a_slow_agent_keeps_the_selected_model_and_does_not_become_a_new_default() {
        let current = agent_config("acp/claude-acp#opus", "claude-acp@0.66.0#opus");
        let report = ModelDiscovery {
            families: vec![DiscoveredFamily::Agent {
                id: "claude-acp".into(),
                selectors: None,
            }],
            ..Default::default()
        };
        assert_eq!(
            reconcile_default(&report, Some(&current.id), std::slice::from_ref(&current))
                .as_deref(),
            Some("acp/claude-acp#opus")
        );
        assert_eq!(reconcile_default(&report, None, &[current]), None);
    }

    #[test]
    fn an_installed_agent_timeout_adds_only_its_unverified_default_profile() {
        let batch = agent_discovery_batch(
            AcpLaunchSpec {
                registry_id: "gemini".into(),
                name: "Gemini CLI".into(),
                version: "0.46.0".into(),
                command: PathBuf::from("/installed/gemini"),
                args: vec!["--acp".into()],
                env: Default::default(),
            },
            Err(
                codypendent_integrations::acp_client::AcpClientError::Handshake(
                    "Automatic discovery timed out".into(),
                ),
            ),
        );
        assert_eq!(batch.provider.state, "unavailable");
        assert!(batch.provider.detail.contains("timed out"));
        assert_eq!(batch.models.len(), 1);
        assert_eq!(batch.models[0].id.0, "acp/gemini");
        assert_eq!(batch.models[0].model, "gemini");
        assert_eq!(batch.models[0].context_tokens, None);
        let families = vec![batch.family.unwrap()];
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("models.toml");
        let (added, default_model, available) =
            persist_candidates(&path, batch.models.clone(), &families, Vec::new()).unwrap();
        assert_eq!(added, ["acp/gemini"]);
        assert_eq!(default_model, None);
        assert!(available.is_empty());

        let selected = agent_config(
            "acp/gemini#existing-choice",
            "gemini@0.46.0#existing-choice",
        );
        let base = agent_config("acp/gemini", "gemini@0.46.0");
        codypendent_runtime::models_file::write_model_entries(
            &path,
            &[selected.clone(), base.clone()],
        )
        .unwrap();
        persist_candidates(&path, batch.models, &families, Vec::new()).unwrap();
        let configured = load_models(&path).unwrap();
        assert!(configured.contains(&selected));
        assert!(configured.contains(&base));
        let report = ModelDiscovery {
            families,
            ..Default::default()
        };
        assert_eq!(
            reconcile_default(&report, Some(&selected.id), &configured).as_deref(),
            Some("acp/gemini#existing-choice")
        );
    }

    #[test]
    fn startup_and_manual_scans_never_replace_subscription_or_hosted_pins() {
        let selected = agent_config("acp/claude-acp#opus", "claude-acp#opus");
        let connected = agent_config("acp/codex-acp", "codex-acp");
        let configured = [selected.clone(), connected.clone()];
        let report = ModelDiscovery {
            default_model: Some(connected.id.0.clone()),
            available_default_profiles: vec![connected.id.0.clone()],
            detected: vec![DetectedProvider {
                id: "claude-acp".into(),
                name: "Claude Code".into(),
                kind: "agent".into(),
                state: "unavailable".into(),
                detail: "Timed out".into(),
            }],
            ..Default::default()
        };
        for pin in [
            "acp/claude-acp#opus",
            "acp/missing",
            HOSTED_AUTO_MODEL_ID,
            HOSTED_CRITIQUE_MODEL_ID,
        ] {
            let id = ModelId(pin.to_owned());
            assert_eq!(
                select_default(&report, Some(&id), &configured, true).as_deref(),
                Some(pin)
            );
        }
        assert_eq!(
            select_default(&report, Some(&selected.id), &configured, false).as_deref(),
            Some("acp/claude-acp#opus")
        );
        assert_eq!(
            select_default(
                &ModelDiscovery::default(),
                Some(&selected.id),
                &configured,
                true
            )
            .as_deref(),
            Some("acp/claude-acp#opus")
        );
    }

    #[test]
    fn a_live_provider_list_repairs_a_retired_catalog_default() {
        let old = config("hosted/retired", "retired");
        let current = config("hosted/current", "current");
        let report = ModelDiscovery {
            default_model: Some(current.id.0.clone()),
            available_default_profiles: vec![current.id.0.clone()],
            families: vec![DiscoveredFamily::Endpoint {
                provider_id: "ollama".into(),
                endpoint: old.base_url.clone(),
                models: vec!["current".into()],
                complete: true,
            }],
            ..Default::default()
        };
        assert_eq!(
            reconcile_default(&report, Some(&old.id), &[old.clone(), current]).as_deref(),
            Some("hosted/current")
        );
        let no_metadata = ModelDiscovery::default();
        assert_eq!(
            reconcile_default(&no_metadata, Some(&old.id), std::slice::from_ref(&old)).as_deref(),
            Some("hosted/retired")
        );
    }

    #[test]
    fn only_a_complete_live_list_removes_retired_automatic_profiles() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("models.toml");
        let retired = config("ollama/retired", "retired");
        let manual = config("my-retired-model", "retired");
        let current = config("ollama/current", "current");
        codypendent_runtime::models_file::write_model_entries(
            &path,
            &[retired.clone(), manual.clone()],
        )
        .unwrap();
        let family = |complete| DiscoveredFamily::Endpoint {
            provider_id: "ollama".into(),
            endpoint: current.base_url.clone(),
            models: vec!["current".into()],
            complete,
        };
        persist_candidates(&path, vec![current.clone()], &[family(false)], Vec::new()).unwrap();
        assert!(load_models(&path).unwrap().contains(&retired));
        let families = vec![family(true)];
        let (_, default_model, available_default_profiles) =
            persist_candidates(&path, vec![current], &families, Vec::new()).unwrap();
        let configured = load_models(&path).unwrap();
        assert!(!configured.contains(&retired));
        assert!(configured.contains(&manual));
        let report = ModelDiscovery {
            default_model,
            available_default_profiles,
            families,
            ..Default::default()
        };
        assert_eq!(
            reconcile_default(&report, Some(&retired.id), &configured).as_deref(),
            Some("ollama/current")
        );
    }

    #[tokio::test]
    async fn hosted_discovery_uses_existing_auth_and_only_the_account_model_list() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0_u8; 4096];
            let count = stream.read(&mut request).unwrap();
            let request = String::from_utf8_lossy(&request[..count]).to_lowercase();
            assert!(request.starts_with("get /v1/models "));
            assert!(request.contains("authorization: bearer fixture-only-key"));
            let body = r#"{"data":[{"id":"account-coder"},{"id":"text-embedding-3-large"}]}"#;
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        });
        let provider: Provider = toml::from_str(&format!("id = 'hosted-test'\nname = 'Hosted test'\nprotocol = 'openai-chat'\nbase_url = 'http://{address}/v1'\nlocal = false\nauth = [{{ kind = 'api_key', env = ['UNSET_DISCOVERY_TEST_KEY'] }}]")).unwrap();
        let batch =
            discover_hosted(provider, reqwest::Client::new(), "fixture-only-key".into()).await;
        assert_eq!(batch.provider.state, "listed");
        assert_eq!(batch.models.len(), 1);
        assert_eq!(batch.models[0].model, "account-coder");
        assert!(!serde_json::to_string(&batch.provider)
            .unwrap()
            .contains("fixture-only-key"));
        server.join().unwrap();
    }

    #[tokio::test]
    async fn ollama_metadata_omits_decision_and_gone_models_without_generating() {
        use std::io::{BufRead, Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            for _ in 0..4 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = std::io::BufReader::new(&mut stream);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                assert!(line.starts_with("POST /api/show "));
                let mut length = 0;
                loop {
                    line.clear();
                    reader.read_line(&mut line).unwrap();
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(value) = line.to_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                let request: serde_json::Value = serde_json::from_slice(&body).unwrap();
                let (status, body) = match request["model"].as_str().unwrap() {
                    "decision" => ("200 OK", r#"{"capabilities":["decision"]}"#),
                    "gone" => ("410 Gone", "{}"),
                    "chat" => ("200 OK", r#"{"capabilities":["completion","tools"]}"#),
                    _ => ("200 OK", "{}"),
                };
                write!(stream, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
        });
        let names = ["decision", "gone", "chat", "unknown"]
            .map(str::to_string)
            .to_vec();
        let filtered = filter_ollama_chat_models(
            &reqwest::Client::new(),
            &format!("http://{address}/v1"),
            names,
        )
        .await;
        assert_eq!(filtered, ["chat", "unknown"]);
        server.join().unwrap();
    }

    #[tokio::test]
    #[ignore = "checks installed agents without submitting any prompts"]
    async fn installed_agents_are_discovered_without_changing_user_configuration() {
        let directory = tempfile::tempdir().unwrap();
        let report = discover_models_in(directory.path(), None, &mut |_| async { Ok(()) })
            .await
            .unwrap();
        for provider in &report.detected {
            eprintln!(
                "{}: {} ({})",
                provider.name, provider.state, provider.detail
            );
        }
        eprintln!(
            "{} profiles; default {:?}",
            report.added.len(),
            report.default_model
        );
        assert!(
            !report.added.is_empty(),
            "this machine has installed ACP agents"
        );
        assert!(report.default_model.is_some());
        assert!(!load_models(&directory.path().join("models.toml"))
            .unwrap()
            .is_empty());
    }
}
