//! Connect a configured provider/model/endpoint to its local procedure library.
mod subscription;
pub(crate) use subscription::{
    feedback_vote, record_vote, requested_suite, Evidence, SubscriptionFeedback,
    SubscriptionLearning,
};

use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use codypendent_protocol::RunId;
use codypendent_runtime::model_feedback::{
    ActiveGuidance, ModelFeedback, SkillContext, SkillObservations,
};
use codypendent_runtime::models::ModelConfig;

use crate::model_skills::{ModelSkillLibrary, SkillFamily, SkillSignal};

pub(crate) struct LibraryFeedback(Arc<ModelSkillLibrary>);

impl LibraryFeedback {
    pub(crate) fn for_model(data_dir: &Path, cfg: &ModelConfig) -> Arc<dyn ModelFeedback> {
        // Profile aliases intentionally share learning for the same underlying
        // route. The library hashes this unambiguous coordinate before storage.
        let identity = serde_json::json!([
            cfg.provider,
            cfg.provider_id,
            cfg.model,
            cfg.base_url.trim_end_matches('/')
        ])
        .to_string();
        Arc::new(Self(Arc::new(ModelSkillLibrary::new(data_dir, &identity))))
    }
}

#[async_trait]
impl ModelFeedback for LibraryFeedback {
    async fn guidance(&self, context: SkillContext) -> ActiveGuidance {
        let library = self.0.clone();
        let result = tokio::task::spawn_blocking(move || -> std::io::Result<ActiveGuidance> {
            let mut active = Vec::new();
            let mut verification = false;
            for (enabled, family) in [
                (context.navigation, SkillFamily::Navigation),
                (context.verification, SkillFamily::Verification),
                (context.tools, SkillFamily::ToolCalls),
            ] {
                if enabled {
                    if let Some(procedure) = library.guidance(family)? {
                        verification |= matches!(family, SkillFamily::Verification);
                        active.push(procedure);
                    }
                }
            }
            Ok(ActiveGuidance {
                text: active.join("\n"),
                verification,
            })
        })
        .await;
        match result {
            Ok(Ok(text)) => text,
            error => {
                tracing::warn!(?error, "could not read model skills");
                ActiveGuidance::default()
            }
        }
    }

    async fn record(&self, run_id: RunId, observations: SkillObservations) {
        let library = self.0.clone();
        let result = tokio::task::spawn_blocking(move || -> std::io::Result<()> {
            for (observation, family) in [
                (observations.navigation, SkillFamily::Navigation),
                (observations.verification, SkillFamily::Verification),
                (observations.tools, SkillFamily::ToolCalls),
            ] {
                let signal = match observation {
                    Some(true) => SkillSignal::Clean,
                    Some(false) => SkillSignal::NeedsHelp,
                    None => SkillSignal::Unknown,
                };
                library.record(run_id, family, signal)?;
            }
            Ok(())
        })
        .await;
        if !matches!(result, Ok(Ok(()))) {
            tracing::warn!(?result, %run_id, "could not record model skill evidence");
        }
    }
}
