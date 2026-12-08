use codypendent_runtime::auto_review::{ApprovalMode, ApprovalSettings};

#[tauri::command]
pub async fn approval_settings(session_id: Option<String>) -> Result<ApprovalSettings, String> {
    let paths = crate::runtime_paths::resolve().map_err(|error| error.to_string())?;
    let repository = if let Some(session) = session_id {
        let pool =
            codypendent_knowledge::db::open_read_only(&paths.data_dir.join("codypendent.db"))
                .await
                .map_err(|error| error.to_string())?;
        let result = repository_for_session(&pool, &session).await;
        pool.close().await;
        result?
    } else {
        crate::repository::selected_repository()
            .map_err(|error| error.to_string())?
            .map(|repository| std::path::PathBuf::from(repository.path))
    };
    tauri::async_runtime::spawn_blocking(move || {
        codypendent_runtime::auto_review::approval_settings(
            &paths.config_dir,
            repository.as_deref(),
        )
        .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

async fn repository_for_session(
    pool: &sqlx::SqlitePool,
    session: &str,
) -> Result<Option<std::path::PathBuf>, String> {
    let session = session
        .parse::<codypendent_protocol::SessionId>()
        .map_err(|_| "The selected chat has an invalid identity.".to_string())?;
    let repository = codypendent_knowledge::client_views::session_identity(pool, session)
        .await
        .map_err(|error| error.to_string())?
        .repository;
    if repository.as_ref().is_some_and(|path| !path.is_absolute()) {
        return Err("The selected chat has an invalid repository path.".into());
    }
    Ok(repository)
}

#[tauri::command]
pub async fn set_approval_mode(mode: ApprovalMode) -> Result<(), String> {
    let paths = crate::runtime_paths::resolve().map_err(|error| error.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        codypendent_runtime::auto_review::set_approval_mode(&paths.config_dir, mode)
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use codypendent_protocol::{AgentMode, CommandBody, SessionId};

    async fn pool() -> sqlx::SqlitePool {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::query("CREATE TABLE sessions (id TEXT PRIMARY KEY, workspace_id TEXT, repository TEXT, forked_from_session_id TEXT, tombstoned_at TEXT)").execute(&pool).await.unwrap();
        sqlx::query("CREATE TABLE commands (session_id TEXT, status TEXT, body TEXT)")
            .execute(&pool)
            .await
            .unwrap();
        pool
    }

    async fn session(
        pool: &sqlx::SqlitePool,
        repository: Option<&str>,
        parent: Option<SessionId>,
    ) -> SessionId {
        let session = SessionId::new();
        sqlx::query(
            "INSERT INTO sessions (id, repository, forked_from_session_id) VALUES (?, ?, ?)",
        )
        .bind(session.to_string())
        .bind(repository)
        .bind(parent.map(|id| id.to_string()))
        .execute(pool)
        .await
        .unwrap();
        session
    }

    async fn start(pool: &sqlx::SqlitePool, session: SessionId, repository: &str, status: &str) {
        let command = CommandBody::StartRun {
            session_id: session,
            objective: "inspect".into(),
            mode: AgentMode::Build,
            repository: Some(repository.into()),
            model: None,
        };
        sqlx::query("INSERT INTO commands (session_id, status, body) VALUES (?, ?, ?)")
            .bind(session.to_string())
            .bind(status)
            .bind(serde_json::to_string(&command).unwrap())
            .execute(pool)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn history_uses_recorded_repository_and_missing_or_deleted_chats_fail() {
        let pool = pool().await;
        let modern = session(&pool, Some("/repository/old"), None).await;
        start(&pool, modern, "/repository/different", "applied").await;
        assert_eq!(
            repository_for_session(&pool, &modern.to_string())
                .await
                .unwrap(),
            Some("/repository/old".into())
        );
        let empty = session(&pool, None, None).await;
        assert_eq!(
            repository_for_session(&pool, &empty.to_string())
                .await
                .unwrap(),
            None
        );
        assert!(repository_for_session(&pool, &SessionId::new().to_string())
            .await
            .is_err());
        assert!(repository_for_session(&pool, "invalid").await.is_err());
        sqlx::query("UPDATE sessions SET tombstoned_at = 'deleted' WHERE id = ?")
            .bind(modern.to_string())
            .execute(&pool)
            .await
            .unwrap();
        assert!(repository_for_session(&pool, &modern.to_string())
            .await
            .is_err());
    }

    #[tokio::test]
    async fn legacy_and_fork_history_recover_only_trusted_repository_provenance() {
        let pool = pool().await;
        let legacy = session(&pool, None, None).await;
        start(&pool, legacy, "/repository/legacy", "applied").await;
        start(&pool, legacy, "/repository/unapplied", "received").await;
        let fork = session(&pool, None, Some(legacy)).await;
        for selected in [legacy, fork] {
            assert_eq!(
                repository_for_session(&pool, &selected.to_string())
                    .await
                    .unwrap(),
                Some("/repository/legacy".into())
            );
        }
    }

    #[tokio::test]
    async fn invalid_recorded_and_inherited_paths_never_fall_back_to_global() {
        let pool = pool().await;
        let modern = session(&pool, Some(""), None).await;
        assert!(repository_for_session(&pool, &modern.to_string())
            .await
            .is_err());
        let legacy = session(&pool, None, None).await;
        start(&pool, legacy, "relative/repository", "applied").await;
        let fork = session(&pool, None, Some(legacy)).await;
        for selected in [legacy, fork] {
            assert!(repository_for_session(&pool, &selected.to_string())
                .await
                .is_err());
        }
    }
}
