use super::{authorize, TerminalState};
use crate::workspace_files::in_repository;
use codypendent_protocol::SessionId;
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;
use tauri::{ipc::Channel, Manager, Runtime, Webview};
use tokio::sync::mpsc;

mod catalog;
mod launch;
mod project;
mod task;

pub(crate) use catalog::Runner;

pub(crate) fn reviewed_test(
    root: &std::path::Path,
    request: Request,
) -> anyhow::Result<(Runner, std::process::Command)> {
    let Request::Test { runner, .. } = &request else {
        anyhow::bail!("Choose a Test Explorer case for isolated verification.");
    };
    Ok((*runner, launch::prepare(root, request)?))
}

pub(super) type Tasks = HashMap<SessionId, Job>;

pub(super) struct Job {
    pub(super) repository: String,
    control: mpsc::Sender<Action>,
}

#[derive(Clone, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BreakpointFile {
    path: String,
    lines: Vec<usize>,
    #[serde(default)]
    conditions: HashMap<String, String>,
}

#[derive(Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub(crate) enum Request {
    Debug {
        path: String,
        lines: Vec<usize>,
        #[serde(default)]
        conditions: HashMap<String, String>,
        #[serde(default)]
        watches: Vec<String>,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default, rename = "skipEntry")]
        skip_entry: bool,
        #[serde(default)]
        modules: Vec<BreakpointFile>,
    },
    Profile {
        path: String,
        #[serde(default)]
        args: Vec<String>,
    },
    Task {
        path: String,
        program: String,
        args: Vec<String>,
    },
    Test {
        path: String,
        runner: catalog::Runner,
        name: String,
        coverage: bool,
    },
}

#[derive(Deserialize, Copy, Clone)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Action {
    Continue,
    Next,
    Into,
    Out,
    Stop,
}

#[tauri::command]
pub(crate) async fn discover_tests<R: Runtime>(
    webview: Webview<R>,
    page_key: String,
    repository: String,
) -> Result<catalog::Catalog, String> {
    authorize(&webview, &page_key)?;
    in_repository(repository, catalog::discover).await
}

#[tauri::command]
pub(crate) async fn discover_project_tools<R: Runtime>(
    webview: Webview<R>,
    page_key: String,
    repository: String,
) -> Result<project::Catalog, String> {
    authorize(&webview, &page_key)?;
    in_repository(repository, project::discover).await
}

fn register<R: Runtime>(
    webview: &Webview<R>,
    page_key: &str,
    repository: String,
    id: SessionId,
    control: mpsc::Sender<Action>,
) -> Result<(), String> {
    let state = webview.state::<TerminalState>();
    let mut workbench = state.lock();
    if workbench.page.as_deref() != Some(page_key) {
        return Err(super::UNAUTHORIZED.into());
    }
    if workbench.tasks.len() >= 2 || workbench.tasks.contains_key(&id) {
        return Err("Stop a running job first.".into());
    }
    workbench.tasks.insert(
        id,
        Job {
            repository,
            control,
        },
    );
    Ok(())
}

#[tauri::command]
pub(crate) async fn dev_start<R: Runtime>(
    webview: Webview<R>,
    page_key: String,
    repository: String,
    id: SessionId,
    request: Request,
    events: Channel<Value>,
) -> Result<(), String> {
    authorize(&webview, &page_key)?;
    let (tx, rx) = mpsc::channel(2);
    register(&webview, &page_key, repository.clone(), id, tx)?;
    let mode = task::Mode::from(&request);
    let runner = match &request {
        Request::Test { runner, .. } => Some(*runner),
        _ => None,
    };
    let command = in_repository(repository, move |root| launch::prepare(root, request)).await;
    let state = webview.state::<TerminalState>();
    let outcome = match command {
        Ok(cmd) if state.lock().tasks.contains_key(&id) => task::run(cmd, runner, mode, rx, events)
            .await
            .map_err(|e| e.to_string()),
        Ok(_) => Err("Cancelled".into()),
        Err(error) => Err(error),
    };
    state.lock().tasks.remove(&id);
    outcome
}

#[tauri::command]
pub(crate) fn dev_control<R: Runtime>(
    webview: Webview<R>,
    page_key: String,
    id: SessionId,
    action: Action,
) -> Result<(), String> {
    authorize(&webview, &page_key)?;
    let state = webview.state::<TerminalState>();
    let mut workbench = state.lock();
    if matches!(action, Action::Stop) {
        workbench.tasks.remove(&id);
        return Ok(());
    }
    workbench
        .tasks
        .get(&id)
        .ok_or("The run has ended.")?
        .control
        .try_send(action)
        .map_err(|_| "Debugger is busy or has already stopped.".into())
}

#[cfg(test)]
mod tests;
