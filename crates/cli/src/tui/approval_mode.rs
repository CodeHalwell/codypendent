use std::{
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
};

use codypendent_protocol::{discovery::RuntimePaths, SessionId};
use codypendent_runtime::auto_review::{
    approval_settings, set_approval_mode, ApprovalMode as RuntimeMode,
};
use codypendent_tui::{reduce, Action, AppState, ApprovalMode};
use sqlx::Connection as _;
use tokio::task::JoinHandle;

type Load = Pin<Box<dyn Future<Output = Result<ApprovalMode, String>> + Send>>;

struct Active {
    generation: u64,
    requested: Option<ApprovalMode>,
    task: JoinHandle<Result<ApprovalMode, String>>,
}

#[derive(Default)]
pub(super) struct ApprovalModeLoader {
    generation: u64,
    active: Option<Active>,
    queued: Option<(u64, Option<ApprovalMode>, Load)>,
}

impl ApprovalModeLoader {
    pub fn request(
        &mut self,
        state: &mut AppState,
        paths: &RuntimePaths,
        session: SessionId,
        mode: Option<ApprovalMode>,
    ) {
        let paths = paths.clone();
        self.enqueue(state, mode, async move {
            let repository = session_repository(&paths.data_dir, session)
                .await
                .map_err(|error| error.to_string())?;
            tokio::task::spawn_blocking(move || {
                update(&paths.config_dir, repository.as_deref(), mode)
                    .map_err(|error| error.to_string())
            })
            .await
            .map_err(|error| error.to_string())?
        });
    }

    #[cfg(test)]
    fn request_with(
        &mut self,
        state: &mut AppState,
        mode: Option<ApprovalMode>,
        load: impl FnOnce() -> Result<ApprovalMode, String> + Send + 'static,
    ) {
        self.enqueue(state, mode, async move {
            tokio::task::spawn_blocking(load)
                .await
                .map_err(|error| error.to_string())?
        });
    }

    fn enqueue(
        &mut self,
        state: &mut AppState,
        mode: Option<ApprovalMode>,
        load: impl Future<Output = Result<ApprovalMode, String>> + Send + 'static,
    ) {
        if mode.is_some() && self.active.is_some() {
            return;
        }
        self.generation = self.generation.wrapping_add(1);
        self.queued = Some((self.generation, mode, Box::pin(load)));
        reduce(state, Action::ApprovalModeLoading);
        self.start_next();
    }

    fn start_next(&mut self) {
        if self.active.is_some() {
            return;
        }
        if let Some((generation, requested, load)) = self.queued.take() {
            self.active = Some(Active {
                generation,
                requested,
                task: tokio::spawn(load),
            });
        }
    }

    pub fn is_pending(&self) -> bool {
        self.active.is_some()
    }

    pub async fn next(&mut self) -> Action {
        let Some(active) = self.active.as_mut() else {
            return Action::NoOp;
        };
        let generation = active.generation;
        let requested = active.requested;
        let result = (&mut active.task)
            .await
            .map_err(|error| error.to_string())
            .and_then(|result| result);
        self.active = None;
        self.start_next();
        if generation != self.generation {
            return Action::NoOp;
        }
        Action::ApprovalModeLoaded { result, requested }
    }
}

impl Drop for ApprovalModeLoader {
    fn drop(&mut self) {
        if let Some(active) = &self.active {
            active.task.abort();
        }
    }
}

async fn session_repository(data: &Path, session: SessionId) -> anyhow::Result<Option<PathBuf>> {
    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(data.join("codypendent.db"))
        .read_only(true)
        .busy_timeout(std::time::Duration::from_secs(2));
    let mut connection = sqlx::SqliteConnection::connect_with(&options).await?;
    let repository: Option<Option<String>> =
        sqlx::query_scalar("SELECT repository FROM sessions WHERE id = ?")
            .bind(session.to_string())
            .fetch_optional(&mut connection)
            .await?;
    Ok(repository
        .ok_or_else(|| anyhow::anyhow!("attached session was not found"))?
        .map(PathBuf::from))
}

fn update(
    config: &Path,
    repository: Option<&Path>,
    mode: Option<ApprovalMode>,
) -> anyhow::Result<ApprovalMode> {
    if let Some(mode) = mode {
        let mode = match mode {
            ApprovalMode::Auto => RuntimeMode::Auto,
            ApprovalMode::Ask => RuntimeMode::Ask,
        };
        set_approval_mode(config, mode)?;
    }
    Ok(match approval_settings(config, repository)?.mode {
        RuntimeMode::Auto => ApprovalMode::Auto,
        RuntimeMode::Ask => ApprovalMode::Ask,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[tokio::test]
    async fn pending_write_does_not_block_input_or_claim_requested_mode() {
        let mut state = AppState::new();
        state.approval_mode = Some(ApprovalMode::Ask);
        let mut loader = ApprovalModeLoader::default();
        let (release, wait) = mpsc::channel();
        loader.request_with(&mut state, Some(ApprovalMode::Auto), move || {
            wait.recv().unwrap();
            Ok(ApprovalMode::Ask)
        });
        reduce(&mut state, Action::InputPaste("draft survives".into()));
        assert_eq!(state.composer, "draft survives");
        assert_eq!(state.approval_mode, Some(ApprovalMode::Ask));
        assert!(state.approval_mode_pending);
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(5), loader.next())
                .await
                .is_err()
        );
        release.send(()).unwrap();
        let action = loader.next().await;
        reduce(&mut state, action);
        assert!(!state.approval_mode_pending);
        assert_eq!(state.approval_mode, Some(ApprovalMode::Ask));
        assert!(state
            .notice
            .as_ref()
            .unwrap()
            .0
            .contains("repository requires Ask"));
        assert_eq!(state.composer, "draft survives");
    }

    #[tokio::test]
    async fn failed_read_stays_unknown_and_reports_error() {
        let mut state = AppState::new();
        let mut loader = ApprovalModeLoader::default();
        loader.request_with(&mut state, None, || Err("invalid approval settings".into()));
        let action = loader.next().await;
        reduce(&mut state, action);
        assert_eq!(state.approval_mode, None);
        assert!(!state.approval_mode_pending);
        assert!(state
            .issues
            .iter()
            .any(|issue| issue.contains("invalid approval settings")));
    }

    #[tokio::test]
    async fn session_change_discards_old_result_and_finishes_the_latest_read() {
        let mut state = AppState::new();
        let mut loader = ApprovalModeLoader::default();
        let (release, wait) = mpsc::channel();
        loader.request_with(&mut state, Some(ApprovalMode::Auto), move || {
            wait.recv().unwrap();
            Ok(ApprovalMode::Auto)
        });
        loader.request_with(&mut state, None, || Ok(ApprovalMode::Ask));
        release.send(()).unwrap();
        assert_eq!(loader.next().await, Action::NoOp);
        assert!(state.approval_mode_pending);
        let action = loader.next().await;
        reduce(&mut state, action);
        assert_eq!(state.approval_mode, Some(ApprovalMode::Ask));
        assert!(!state.approval_mode_pending);
    }

    #[tokio::test]
    async fn effective_mode_follows_the_attached_session_repository() {
        let root = tempfile::tempdir().unwrap();
        let paths = RuntimePaths {
            data_dir: root.path().into(),
            config_dir: root.path().join("config"),
            run_dir: root.path().join("run"),
            socket_path: root.path().join("socket"),
            pid_path: root.path().join("pid"),
            log_dir: root.path().join("logs"),
        };
        let a = SessionId::new();
        let b = SessionId::new();
        let repository = root.path().join("repository");
        std::fs::create_dir_all(repository.join(".codypendent")).unwrap();
        std::fs::write(
            repository.join(".codypendent/policy.toml"),
            "[approvals]\nmode = \"ask\"\n",
        )
        .unwrap();
        let options = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(root.path().join("codypendent.db"))
            .create_if_missing(true);
        let mut connection = sqlx::SqliteConnection::connect_with(&options)
            .await
            .unwrap();
        sqlx::query("CREATE TABLE sessions (id TEXT PRIMARY KEY, repository TEXT)")
            .execute(&mut connection)
            .await
            .unwrap();
        for (id, path) in [(a, root.path().join("other-repository")), (b, repository)] {
            sqlx::query("INSERT INTO sessions VALUES (?, ?)")
                .bind(id.to_string())
                .bind(path.to_str().unwrap())
                .execute(&mut connection)
                .await
                .unwrap();
        }
        connection.close().await.unwrap();
        let mut state = AppState::new();
        let mut loader = ApprovalModeLoader::default();
        for (session, expected) in [
            (a, Some(ApprovalMode::Auto)),
            (b, Some(ApprovalMode::Ask)),
            (SessionId::new(), None),
        ] {
            loader.request(&mut state, &paths, session, None);
            let action = loader.next().await;
            reduce(&mut state, action);
            assert_eq!(state.approval_mode, expected);
        }
    }

    #[test]
    fn persisted_auto_rereads_repository_ask() {
        let config = tempfile::tempdir().unwrap();
        let repository = tempfile::tempdir().unwrap();
        std::fs::create_dir(repository.path().join(".codypendent")).unwrap();
        std::fs::write(
            repository.path().join(".codypendent/policy.toml"),
            "[approvals]\nmode = \"ask\"\n",
        )
        .unwrap();
        assert_eq!(
            update(
                config.path(),
                Some(repository.path()),
                Some(ApprovalMode::Auto)
            )
            .unwrap(),
            ApprovalMode::Ask
        );
        assert_eq!(
            approval_settings(config.path(), None).unwrap().mode,
            RuntimeMode::Auto
        );
        assert_eq!(
            update(
                config.path(),
                Some(repository.path()),
                Some(ApprovalMode::Ask)
            )
            .unwrap(),
            ApprovalMode::Ask
        );
    }
}
