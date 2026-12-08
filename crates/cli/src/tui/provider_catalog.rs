use codypendent_protocol::discovery::RuntimePaths;
use codypendent_tui::{reduce, Action, AppState, ProviderCard};
use tokio::task::JoinHandle;

pub(super) struct Projection {
    pub cards: Vec<ProviderCard>,
    pub warnings: Vec<String>,
}

type Load = Box<dyn FnOnce() -> Result<Projection, String> + Send>;

struct Active {
    generation: u64,
    task: JoinHandle<Result<Projection, String>>,
}

#[derive(Default)]
pub(super) struct ProviderCatalogLoader {
    generation: u64,
    queued: Option<(u64, Load)>,
    active: Option<Active>,
}

impl ProviderCatalogLoader {
    pub fn request(&mut self, state: &mut AppState, paths: &RuntimePaths) {
        let paths = paths.clone();
        self.request_with(state, move || {
            let mut warnings = Vec::new();
            let cards = super::load_provider_cards(&paths, &mut warnings);
            Ok(Projection { cards, warnings })
        });
    }

    fn request_with(
        &mut self,
        state: &mut AppState,
        load: impl FnOnce() -> Result<Projection, String> + Send + 'static,
    ) {
        self.generation = self.generation.wrapping_add(1);
        self.queued = Some((self.generation, Box::new(load)));
        reduce(state, Action::ProviderCatalogLoading);
        self.start_next();
    }

    fn start_next(&mut self) {
        if self.active.is_some() {
            return;
        }
        if let Some((generation, load)) = self.queued.take() {
            self.active = Some(Active {
                generation,
                task: tokio::task::spawn_blocking(load),
            });
        }
    }

    pub fn is_pending(&self) -> bool {
        self.active.is_some()
    }

    pub async fn next(&mut self) -> Option<Result<Projection, String>> {
        let active = self.active.as_mut()?;
        let generation = active.generation;
        let result = (&mut active.task)
            .await
            .map_err(|error| error.to_string())
            .and_then(|result| result);
        self.active = None;
        self.start_next();
        (generation == self.generation).then_some(result)
    }
}

impl Drop for ProviderCatalogLoader {
    fn drop(&mut self) {
        if let Some(active) = &self.active {
            active.task.abort();
        }
    }
}

pub(super) fn apply(state: &mut AppState, result: Result<Projection, String>) {
    match result {
        Ok(projection) => {
            for warning in projection.warnings {
                reduce(state, Action::Issue(warning));
            }
            reduce(state, Action::ProviderCatalogLoaded(projection.cards));
        }
        Err(error) => {
            reduce(
                state,
                Action::Issue(format!("provider discovery failed: {error}")),
            );
            reduce(state, Action::ProviderCatalogFailed(error));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codypendent_protocol::ModelId;
    use codypendent_tui::state::ProviderCatalogStatus;
    use codypendent_tui::Overlay;
    use std::sync::mpsc;
    use std::time::Duration;

    fn card(id: &str) -> ProviderCard {
        ProviderCard {
            id: id.to_owned(),
            name: id.to_owned(),
            protocol: "acp".to_owned(),
            auth: "none".to_owned(),
            local: true,
            requires_key: false,
            can_list_models: true,
            available: true,
            catalog_models: 0,
            has_key: false,
        }
    }

    fn projection(ids: &[&str]) -> Result<Projection, String> {
        Ok(Projection {
            cards: ids.iter().map(|id| card(id)).collect(),
            warnings: Vec::new(),
        })
    }

    #[tokio::test]
    async fn blocked_discovery_keeps_the_composer_and_model_choice_usable() {
        let mut loader = ProviderCatalogLoader::default();
        let mut state = AppState::new();
        state.pending_model = Some(ModelId("chosen-model".to_owned()));
        let (release, gate) = mpsc::channel();
        let (started, entered) = mpsc::channel();
        loader.request_with(&mut state, move || {
            started.send(()).expect("signal started");
            gate.recv_timeout(Duration::from_secs(2))
                .expect("release fixture");
            projection(&["discovered"])
        });
        entered
            .recv_timeout(Duration::from_secs(1))
            .expect("worker started");
        for character in "unsent draft".chars() {
            reduce(&mut state, Action::InputChar(character));
        }
        assert_eq!(state.composer, "unsent draft");
        assert_eq!(
            state.provider_catalog_status,
            ProviderCatalogStatus::Loading
        );
        assert!(!loader.active.as_ref().expect("active").task.is_finished());
        release.send(()).expect("release worker");
        apply(&mut state, loader.next().await.expect("current result"));
        assert_eq!(state.composer, "unsent draft");
        assert_eq!(
            state.pending_model,
            Some(ModelId("chosen-model".to_owned()))
        );
        assert_eq!(state.provider_catalog_status, ProviderCatalogStatus::Idle);
    }

    #[tokio::test]
    async fn newer_requests_coalesce_and_discard_stale_catalogs() {
        let mut loader = ProviderCatalogLoader::default();
        let mut state = AppState::new();
        state.providers = vec![card("keep")];
        state.overlay = Overlay::ProviderPicker {
            query: "keep".to_owned(),
            selected: 0,
        };
        let (release, gate) = mpsc::channel();
        loader.request_with(&mut state, move || {
            gate.recv_timeout(Duration::from_secs(2))
                .expect("release fixture");
            projection(&["stale"])
        });
        loader.request_with(&mut state, || panic!("superseded work must not start"));
        loader.request_with(&mut state, || projection(&["new", "keep"]));
        release.send(()).expect("release worker");
        assert!(loader.next().await.is_none());
        assert_eq!(state.providers[0].id, "keep");
        assert_eq!(
            state.provider_catalog_status,
            ProviderCatalogStatus::Loading
        );
        apply(&mut state, loader.next().await.expect("latest result"));
        assert_eq!(state.providers[1].id, "keep");
        assert_eq!(
            state.overlay,
            Overlay::ProviderPicker {
                query: "keep".to_owned(),
                selected: 0
            }
        );
        assert_eq!(state.selected_provider, 1);
    }

    #[tokio::test]
    async fn failed_discovery_preserves_known_rows_query_and_draft() {
        let mut loader = ProviderCatalogLoader::default();
        let mut state = AppState::new();
        state.providers = vec![card("keep")];
        state.composer = "unsent draft".to_owned();
        state.pending_model = Some(ModelId("chosen-model".to_owned()));
        state.overlay = Overlay::ProviderPicker {
            query: "keep".to_owned(),
            selected: 0,
        };
        loader.request_with(&mut state, || Err("synthetic failure".to_owned()));
        apply(&mut state, loader.next().await.expect("current result"));
        assert_eq!(state.providers[0].id, "keep");
        assert_eq!(state.composer, "unsent draft");
        assert_eq!(
            state.pending_model,
            Some(ModelId("chosen-model".to_owned()))
        );
        assert_eq!(
            state.overlay,
            Overlay::ProviderPicker {
                query: "keep".to_owned(),
                selected: 0
            }
        );
        assert_eq!(
            state.provider_catalog_status,
            ProviderCatalogStatus::Failed("synthetic failure".to_owned())
        );
        assert!(state
            .issues
            .iter()
            .any(|issue| issue.contains("synthetic failure")));
    }
}
