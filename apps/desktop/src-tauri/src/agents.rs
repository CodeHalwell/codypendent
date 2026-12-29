//! A batch fans out to independent daemon sessions, never the chat connection.
//! Build mode owns worktree leases, policy, checkpoints and cleanup in the daemon.
mod progress;
#[cfg(test)]
mod tests;

use crate::daemon::DaemonClient;
use crate::terminal::authorize;
use codypendent_protocol::{
    AgentId, AgentMode, ApprovalDecision, ApprovalId, ApprovalScope, ArtifactId, ModelId,
    QuestionId, QuestionOutcome,
};
use progress::{Phase, Progress, Sink};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex, MutexGuard};
use tauri::{AppHandle, Manager, Runtime, State, Webview};
use tokio::sync::Notify;

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct Task {
    objective: String,
    model: ModelId,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|error| error.into_inner())
}

struct Job {
    progress: Mutex<Progress>,
    client: Mutex<Option<Arc<DaemonClient>>>,
    wake: Notify,
}

impl Job {
    fn new(task: Task) -> Arc<Self> {
        Arc::new(Self {
            progress: Mutex::new(Progress::new(task)),
            client: Mutex::new(None),
            wake: Notify::new(),
        })
    }

    fn view(&self) -> MutexGuard<'_, Progress> {
        lock(&self.progress)
    }

    fn connected(&self) -> Result<Arc<DaemonClient>, String> {
        lock(&self.client)
            .clone()
            .ok_or_else(|| "Agent disconnected".into())
    }

    fn cancel(&self) {
        let mut view = self.view();
        if !view.terminal() {
            view.phase = Phase::Stopping;
            view.error = None;
            self.wake.notify_one();
        }
    }

    fn cancelled_before_start(&self) -> bool {
        let mut view = self.view();
        if view.phase == Phase::Stopping {
            view.finish(Phase::Cancelled, None);
        }
        view.terminal()
    }

    async fn run(self: Arc<Self>, repository: String) {
        if self.cancelled_before_start() {
            return;
        }
        let sink = Arc::new(Sink(Arc::downgrade(&self)));
        let result = match connect(repository, sink.clone()).await {
            Ok(client) => {
                *lock(&self.client) = Some(client.clone());
                let result = self.execute(&client, &sink).await;
                lock(&self.client).take();
                client.shutdown().await;
                result
            }
            Err(error) => Err(error),
        };
        if let Err(error) = result {
            let mut view = self.view();
            if !view.terminal() {
                view.finish(Phase::Failed, Some(format!("{error:#}")));
            }
        }
    }

    async fn execute(&self, client: &DaemonClient, sink: &Arc<Sink>) -> anyhow::Result<()> {
        if self.cancelled_before_start() {
            return Ok(());
        }
        let task = self.view().task.clone();
        let handle = client
            .start_objective(
                task.objective,
                AgentMode::Build,
                Some(task.model),
                None,
                sink,
            )
            .await?;
        {
            let mut view = self.view();
            view.session = Some(handle.session_id);
            view.run = handle.run_id.or(view.run);
        }
        // Cancellation may have arrived while CreateSession or StartRun was
        // awaiting its reply. Keep listening until the daemon confirms an outcome.
        let mut sent = false;
        loop {
            let cancel = {
                let view = self.view();
                if view.terminal() {
                    return Ok(());
                }
                view.run.filter(|_| view.phase == Phase::Stopping && !sent)
            };
            if let Some(id) = cancel {
                match client.cancel_run(id).await {
                    Ok(()) => sent = true,
                    Err(error) => {
                        let mut view = self.view();
                        if !view.terminal() {
                            view.phase = Phase::Running;
                            view.error = Some(format!("Cancellation failed: {error}"));
                        }
                    }
                }
            }
            self.wake.notified().await;
        }
    }
}

async fn connect(repository: String, sink: Arc<Sink>) -> anyhow::Result<Arc<DaemonClient>> {
    let paths = crate::runtime_paths::resolve()?;
    let workspace = crate::repository::workspace_for_connection();
    let (client, _) =
        DaemonClient::connect_as(&paths.socket_path, Some(repository), Some(workspace), sink)
            .await?;
    Ok(client)
}

struct Batch {
    repository: String,
    jobs: Vec<Arc<Job>>,
}

impl Batch {
    fn active(&self) -> bool {
        self.jobs.iter().any(|job| !job.view().terminal())
    }

    fn snapshots(&self) -> Vec<Progress> {
        self.jobs.iter().map(|job| job.view().clone()).collect()
    }
}

#[derive(Default)]
pub(crate) struct AgentState(Mutex<Option<Batch>>);

impl AgentState {
    fn job(&self, repository: &str, id: AgentId) -> Result<Arc<Job>, String> {
        lock(&self.0)
            .as_ref()
            .filter(|batch| batch.repository == repository)
            .and_then(|batch| batch.jobs.iter().find(|job| job.view().id == id).cloned())
            .ok_or_else(|| "Agent no longer belongs to the current batch".into())
    }

    fn launch(&self, repository: String, tasks: Vec<Task>) -> Result<Vec<Progress>, String> {
        let mut current = lock(&self.0);
        if current.as_ref().is_some_and(Batch::active) {
            return Err("Finish or cancel the current agents first.".into());
        }
        let batch = Batch {
            repository,
            jobs: tasks.into_iter().map(Job::new).collect(),
        };
        for job in &batch.jobs {
            tokio::spawn(job.clone().run(batch.repository.clone()));
        }
        let views = batch.snapshots();
        *current = Some(batch);
        Ok(views)
    }
}

pub(crate) fn cancel_all<R: Runtime>(app: &AppHandle<R>) {
    if let Some(state) = app.try_state::<AgentState>() {
        if let Some(batch) = lock(&state.0).as_ref() {
            for job in &batch.jobs {
                job.cancel();
            }
        }
    }
}

fn validate_tasks(tasks: &[Task]) -> Result<(), String> {
    if !(1..=4).contains(&tasks.len()) {
        return Err("Choose one to four tasks.".into());
    }
    for task in tasks {
        if task.objective.trim().is_empty() || task.objective.len() > 16_384 {
            return Err("Each task needs an objective of up to 16 KB.".into());
        }
        if task.model.0.trim().is_empty() {
            return Err("Choose a model for every agent.".into());
        }
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn agents_start<R: Runtime>(
    webview: Webview<R>,
    state: State<'_, AgentState>,
    page_key: String,
    repository: String,
    tasks: Vec<Task>,
) -> Result<Vec<Progress>, String> {
    authorize(&webview, &page_key)?;
    validate_tasks(&tasks)?;
    let selected = tokio::task::spawn_blocking(crate::repository::selected_repository)
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    if selected.as_ref().map(|s| &s.path) != Some(&repository) {
        return Err("Choose the current repository before starting agents.".into());
    }
    authorize(&webview, &page_key)?;
    state.launch(repository, tasks)
}

#[tauri::command]
pub(crate) fn agents_list<R: Runtime>(
    webview: Webview<R>,
    state: State<'_, AgentState>,
    page_key: String,
    repository: String,
) -> Result<Vec<Progress>, String> {
    authorize(&webview, &page_key)?;
    let current = lock(&state.0);
    match current.as_ref() {
        Some(batch) if batch.repository == repository => Ok(batch.snapshots()),
        Some(batch) if batch.active() => Err(format!(
            "Return to {} to manage the running agents.",
            batch.repository
        )),
        _ => Ok(vec![]),
    }
}

#[tauri::command]
pub(crate) fn agents_cancel<R: Runtime>(
    webview: Webview<R>,
    state: State<'_, AgentState>,
    page_key: String,
    repository: String,
    id: AgentId,
) -> Result<(), String> {
    authorize(&webview, &page_key)?;
    state.job(&repository, id)?.cancel();
    Ok(())
}

#[tauri::command]
pub(crate) async fn agents_approve<R: Runtime>(
    webview: Webview<R>,
    state: State<'_, AgentState>,
    page_key: String,
    repository: String,
    id: AgentId,
    approval_id: ApprovalId,
    revision: u64,
    approve: bool,
) -> Result<(), String> {
    authorize(&webview, &page_key)?;
    let job = state.job(&repository, id)?;
    if !job.view().pending_approval(approval_id, revision) {
        return Err("This approval is no longer pending for this agent.".into());
    }
    let decision = if approve {
        ApprovalDecision::Approve
    } else {
        ApprovalDecision::Reject
    };
    job.connected()?
        .resolve_approval(approval_id, decision, ApprovalScope::Once)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) async fn agents_answer<R: Runtime>(
    webview: Webview<R>,
    state: State<'_, AgentState>,
    page_key: String,
    repository: String,
    id: AgentId,
    question_id: QuestionId,
    revision: u64,
    outcome: QuestionOutcome,
) -> Result<(), String> {
    authorize(&webview, &page_key)?;
    let job = state.job(&repository, id)?;
    if !job.view().pending_question(question_id, revision) {
        return Err("This question is no longer pending for this agent.".into());
    }
    job.connected()?
        .resolve_question(question_id, outcome)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) async fn agents_patch<R: Runtime>(
    webview: Webview<R>,
    state: State<'_, AgentState>,
    page_key: String,
    repository: String,
    id: AgentId,
    artifact_id: ArtifactId,
) -> Result<String, String> {
    authorize(&webview, &page_key)?;
    let job = state.job(&repository, id)?;
    let artifact = job
        .view()
        .patch
        .as_ref()
        .filter(|patch| patch.artifact.id == artifact_id)
        .map(|patch| patch.artifact.clone())
        .ok_or("The agent's patch changed.")?;
    if artifact.byte_length > 1_000_000 {
        return Err("Patch exceeds 1 MB. Open the session for the full artifact.".into());
    }
    let reader = connect(repository, Arc::new(Sink(std::sync::Weak::new())))
        .await
        .map_err(|e| e.to_string())?;
    let result = reader.read_artifact(&artifact).await;
    reader.shutdown().await;
    String::from_utf8(result.map_err(|e| e.to_string())?)
        .map_err(|_| "Patch is not UTF-8 text.".into())
}
