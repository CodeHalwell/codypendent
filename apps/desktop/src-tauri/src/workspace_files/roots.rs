use std::path::{Path, PathBuf};

use anyhow::{ensure, Context, Result};
use tauri_plugin_dialog::DialogExt as _;

use crate::repository::{self, validate_repository};

fn approved(path: &str) -> Result<PathBuf> {
    let main = repository::selected_repository()?
        .context("Choose a project first")?
        .path;
    if main != path {
        ensure!(
            repository::workspace_folders(&main)?
                .iter()
                .any(|p| p == path),
            "Folder is outside this workspace"
        );
        ensure!(
            validate_repository(Path::new(path))?.path == path,
            "Workspace folder moved"
        );
    }
    Ok(PathBuf::from(path))
}

pub(crate) async fn editor<T: Send + 'static>(
    repository: String,
    work: impl FnOnce(&Path) -> Result<T> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(move || approved(&repository).and_then(|path| work(&path)))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) async fn workspace_folders<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    app: tauri::AppHandle<R>,
    page_key: String,
    repository: String,
    action: String,
    path: Option<String>,
) -> Result<Vec<String>, String> {
    crate::terminal::authorize(&webview, &page_key)?;
    let picked = if action == "add" {
        let (tx, rx) = tokio::sync::oneshot::channel();
        app.dialog()
            .file()
            .set_title("Add checkout to workspace")
            .pick_folder(move |v| {
                let _ = tx.send(v);
            });
        let value = rx.await.map_err(|e| e.to_string())?;
        crate::terminal::authorize(&webview, &page_key)?;
        value
            .map(|p| p.into_path())
            .transpose()
            .map_err(|e| e.to_string())?
    } else {
        None
    };
    super::in_repository(repository.clone(), move |_| {
        match (action.as_str(), picked) {
            ("add", Some(folder)) => {
                repository::change_folders(&repository, validate_repository(&folder)?.path, true)
            }
            ("remove", _) => {
                repository::change_folders(&repository, path.context("Select a folder")?, false)
            }
            ("list" | "add", None) => repository::workspace_folders(&repository),
            _ => anyhow::bail!("Unknown workspace action"),
        }
    })
    .await
}
