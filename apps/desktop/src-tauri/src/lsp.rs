//! A single editor-bound language server on the same lifecycle as the workbench page.
use crate::{language_servers, terminal, workspace_files};
use anyhow::{ensure, Result};
use codypendent_protocol::SessionId;
use serde::Deserialize;
use serde_json::Value;
use std::path::{Path, PathBuf};
use tauri::{ipc::Channel, Manager, Runtime, Webview};
use tokio::sync::{mpsc, oneshot};
use tokio::time::{timeout, Duration};

const DISCOVERY_TIME: Duration = Duration::from_secs(8);

mod client;
mod edits;
mod results;
#[cfg(test)]
mod tests;

type Reply = Result<Value, String>;
type Answer = oneshot::Sender<Reply>;
type Events = Box<dyn Fn(Value) -> Result<()> + Send + Sync>;

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    Hover,
    Completion,
    Definition,
    References,
    Symbols,
    PrepareRename,
    Rename,
    Refactor,
    FixAll,
    OrganizeImports,
    AddImports,
    RemoveImports,
    RangeFormat,
    Format,
    Fixes,
}

#[derive(Deserialize)]
pub(crate) struct EndPosition {
    line: u32,
    character: u32,
}

enum Action {
    Change(String),
    Range(Kind, u32, u32, EndPosition),
    Request(Kind, u32, u32),
    Rename(String, u32, u32),
}

struct Command {
    version: i32,
    action: Action,
    reply: Answer,
}

struct Document {
    root: PathBuf,
    file: PathBuf,
    text: String,
    version: i32,
}

struct Session {
    id: SessionId,
    repository: String,
    commands: mpsc::Sender<Command>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[derive(Default)]
pub(crate) struct State(Option<Session>);

impl State {
    pub(crate) fn repository_changed(&mut self, root: &str) {
        if self.0.as_ref().is_some_and(|s| s.repository != root) {
            self.0 = None;
        }
    }

    fn close(&mut self, id: SessionId) {
        if self.0.as_ref().is_some_and(|s| s.id == id) {
            self.0 = None;
        }
    }

    fn send(&self, id: SessionId, command: Command) -> Result<(), String> {
        let active = self
            .0
            .as_ref()
            .filter(|s| s.id == id)
            .ok_or("The document closed.")?;
        active
            .commands
            .try_send(command)
            .map_err(|_| "Language server is busy or closed.".into())
    }
}

fn check_text(version: i32, text: &str) -> Result<(), String> {
    if version < 1 || text.len() as u64 > workspace_files::PREVIEW_BYTES || text.contains('\0') {
        return Err("Language tools require a versioned text file up to 512 KiB.".into());
    }
    Ok(())
}

fn document_path(root: &Path, path: &str) -> Result<PathBuf> {
    let file = workspace_files::regular_file(root, path)?;
    ensure!(
        file.metadata()?.len() <= workspace_files::PREVIEW_BYTES,
        "File exceeds 512 KiB"
    );
    Ok(root.join(path))
}

#[tauri::command]
pub(crate) async fn lsp_catalog<R: Runtime>(
    webview: Webview<R>,
    page_key: String,
    repository: String,
    path: String,
) -> Result<language_servers::Catalog, String> {
    terminal::authorize(&webview, &page_key)?;
    let job = tokio::task::spawn_blocking(move || -> Result<language_servers::Catalog> {
        let root = crate::repository::selected_for_catalog(&repository)?;
        let file = if path.is_empty() {
            root.clone()
        } else {
            document_path(&root, &path)?
        };
        language_servers::catalog(&root, &file).map_err(anyhow::Error::msg)
    });
    timeout(DISCOVERY_TIME, job)
        .await
        .map_err(|_| "Looking for language servers timed out.")?
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

async fn prepare(
    repository: String,
    path: String,
    server: String,
    text: String,
    version: i32,
) -> Result<(Document, language_servers::Launch), String> {
    let resolve = workspace_files::in_repository(repository, move |root| {
        let file = document_path(root, &path)?;
        let launch = language_servers::resolve(root, &file, &server)?;
        Ok((
            Document {
                root: root.to_owned(),
                file,
                text,
                version,
            },
            launch,
        ))
    });
    timeout(DISCOVERY_TIME, resolve)
        .await
        .map_err(|_| "Language server discovery timed out.")?
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub(crate) async fn lsp_open<R: Runtime>(
    webview: Webview<R>,
    page_key: String,
    repository: String,
    path: String,
    id: SessionId,
    server: String,
    text: String,
    version: i32,
    events: Channel<Value>,
) -> Reply {
    terminal::authorize(&webview, &page_key)?;
    check_text(version, &text)?;
    let (ready, response) = oneshot::channel();
    let (commands, receive) = mpsc::channel(8);
    let emit: Events =
        Box::new(move |v| events.send(v).map_err(|_| anyhow::anyhow!("Editor closed")));
    let workspace = repository.clone();
    webview
        .state::<terminal::TerminalState>()
        .with_language(&page_key, |state| {
            let task = tokio::spawn(async move {
                match prepare(workspace, path, server, text, version).await {
                    Ok((doc, launch)) => client::serve(doc, launch, receive, ready, emit).await,
                    Err(message) => {
                        let _ = ready.send(Err(message));
                    }
                }
            });
            state.0 = Some(Session {
                id,
                repository,
                commands,
                task,
            });
            Ok(())
        })?;
    response.await.map_err(|_| "The document closed.")?
}

async fn dispatch<R: Runtime>(
    webview: Webview<R>,
    key: String,
    id: SessionId,
    version: i32,
    action: Action,
) -> Reply {
    terminal::authorize(&webview, &key)?;
    let (reply, response) = oneshot::channel();
    webview
        .state::<terminal::TerminalState>()
        .with_language(&key, |state| {
            state.send(
                id,
                Command {
                    version,
                    action,
                    reply,
                },
            )
        })?;
    response.await.map_err(|_| "The document closed.")?
}

#[tauri::command]
pub(crate) async fn lsp_change<R: Runtime>(
    webview: Webview<R>,
    page_key: String,
    id: SessionId,
    version: i32,
    text: String,
) -> Reply {
    check_text(version, &text)?;
    dispatch(webview, page_key, id, version, Action::Change(text)).await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub(crate) async fn lsp_request<R: Runtime>(
    webview: Webview<R>,
    page_key: String,
    id: SessionId,
    version: i32,
    kind: Kind,
    line: u32,
    character: u32,
    new_name: Option<String>,
    end: Option<EndPosition>,
) -> Reply {
    let action = if matches!(kind, Kind::Rename) {
        let name = new_name
            .filter(|s| !s.trim().is_empty() && s.len() <= 256 && !s.chars().any(char::is_control))
            .ok_or("Enter a valid new symbol name.")?;
        Action::Rename(name, line, character)
    } else if matches!(kind, Kind::Refactor | Kind::RangeFormat) {
        Action::Range(
            kind,
            line,
            character,
            end.ok_or("Select a range in the document.")?,
        )
    } else {
        Action::Request(kind, line, character)
    };
    dispatch(webview, page_key, id, version, action).await
}

#[tauri::command]
pub(crate) fn lsp_close<R: Runtime>(
    webview: Webview<R>,
    page_key: String,
    id: SessionId,
) -> Result<(), String> {
    terminal::authorize(&webview, &page_key)?;
    webview
        .state::<terminal::TerminalState>()
        .with_language(&page_key, |state| {
            state.close(id);
            Ok(())
        })
}
