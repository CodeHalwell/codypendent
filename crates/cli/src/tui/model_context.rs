use codypendent_protocol::{discovery::RuntimePaths, ModelId};
use codypendent_runtime::{
    model_context::{local_context_editable, set_local_context_tokens},
    models::load_models,
};
use codypendent_tui::Action;
use tokio::task::JoinHandle;

#[derive(Default)]
pub(super) struct ContextWriter {
    active: Option<(ModelId, JoinHandle<Action>)>,
}

impl ContextWriter {
    pub fn request(&mut self, paths: &RuntimePaths, model_id: ModelId, tokens: u64) {
        if self.active.is_some() {
            return;
        }
        let path = paths.data_dir.join("models.toml");
        self.active = Some((
            model_id.clone(),
            tokio::task::spawn_blocking(move || {
                let result = save(&path, &model_id, tokens).map_err(|error| error.to_string());
                Action::ModelContextSaved { model_id, result }
            }),
        ));
    }

    pub fn is_pending(&self) -> bool {
        self.active.is_some()
    }

    pub async fn next(&mut self) -> Action {
        let Some((model_id, task)) = self.active.as_mut() else {
            return Action::NoOp;
        };
        let model_id = model_id.clone();
        let result = task.await;
        self.active = None;
        match result {
            Ok(action) => action,
            Err(error) => Action::ModelContextSaved {
                model_id,
                result: Err(format!("context save task failed: {error}")),
            },
        }
    }
}

pub(super) fn local_models(paths: &RuntimePaths) -> anyhow::Result<Vec<(ModelId, Option<u64>)>> {
    Ok(load_models(&paths.data_dir.join("models.toml"))?
        .into_iter()
        .filter(local_context_editable)
        .map(|config| (config.id, config.context_tokens))
        .collect())
}

fn save(path: &std::path::Path, model_id: &ModelId, tokens: u64) -> anyhow::Result<u64> {
    set_local_context_tokens(path, model_id, tokens)?;
    let configs = load_models(path)?;
    let config = configs
        .iter()
        .find(|config| &config.id == model_id)
        .ok_or_else(|| anyhow::anyhow!("saved model was removed; refresh the model list"))?;
    anyhow::ensure!(
        local_context_editable(config),
        "model no longer supports local context editing"
    );
    config
        .context_tokens
        .filter(|value| *value > 0)
        .ok_or_else(|| anyhow::anyhow!("saved context size is unavailable"))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (tempfile::TempDir, RuntimePaths) {
        let root = tempfile::tempdir().unwrap();
        let paths = RuntimePaths {
            data_dir: root.path().into(),
            config_dir: root.path().join("config"),
            run_dir: root.path().join("run"),
            socket_path: root.path().join("sock"),
            pid_path: root.path().join("pid"),
            log_dir: root.path().join("logs"),
        };
        std::fs::write(root.path().join("models.toml"),"# keep comment\n[[model]]\nid = \"local\"\nprovider = \"openai-compatible\"\nprovider_id = \"ollama\"\nbase_url = \"http://127.0.0.1:11434/v1\"\nmodel = \"qwen3.5:2b\"\napi_key_env = \"\"\ncontext_tokens = 32768\n\n[[model]]\nid = \"hosted\"\nprovider = \"openai-compatible\"\nprovider_id = \"ollama\"\nbase_url = \"http://127.0.0.1:11434/v1\"\nmodel = \"deepseek-v4.1-flash:cloud\"\napi_key_env = \"\"\ncontext_tokens = 131072\n").unwrap();
        (root, paths)
    }
    #[test]
    fn two_sizes_reread_exactly_and_preserve_other_settings() {
        let (_root, paths) = fixture();
        let path = paths.data_dir.join("models.toml");
        for tokens in [16384, 32768] {
            assert_eq!(
                save(&path, &ModelId("local".into()), tokens).unwrap(),
                tokens
            );
            assert_eq!(
                local_models(&paths).unwrap(),
                vec![(ModelId("local".into()), Some(tokens))]
            );
        }
        assert!(std::fs::read_to_string(path)
            .unwrap()
            .contains("# keep comment"));
        assert_eq!(
            load_models(&paths.data_dir.join("models.toml")).unwrap()[1].context_tokens,
            Some(131072)
        );
    }
    #[test]
    fn unsupported_and_invalid_updates_preserve_the_file() {
        let (_root, paths) = fixture();
        let path = paths.data_dir.join("models.toml");
        let before = std::fs::read(&path).unwrap();
        for (id, tokens) in [
            ("hosted", 16384),
            ("local", 0),
            ("missing", 16384),
            ("local", 3000000),
        ] {
            assert!(save(&path, &ModelId(id.into()), tokens).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), before);
        }
    }
    #[tokio::test]
    async fn asynchronous_save_does_not_change_draft_or_pin_before_result() {
        let (_root, paths) = fixture();
        let mut writer = ContextWriter::default();
        let id = ModelId("local".into());
        let mut state = codypendent_tui::AppState::new();
        state.composer = "draft".into();
        state.composer_cursor = state.composer.len();
        state.pending_model = Some(id.clone());
        state.model_context_saving = Some(id.clone());
        writer.request(&paths, id.clone(), 16384);
        assert!(writer.is_pending());
        codypendent_tui::reduce(&mut state, Action::InputPaste(" survives".into()));
        let action = writer.next().await;
        codypendent_tui::reduce(&mut state, action);
        assert_eq!(state.composer, "draft survives");
        assert_eq!(state.pending_model, Some(id));
        assert!(state.model_context_saving.is_none());
    }
}
