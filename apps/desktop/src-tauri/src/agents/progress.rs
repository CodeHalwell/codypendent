use super::{Job, Task};
use crate::daemon::{DaemonFrame, FrameSink};
use codypendent_protocol::{
    AgentId, ApprovalId, ArtifactRef, EventBody, QuestionId, RunDisposition, RunId, SessionId,
};
use serde::Serialize;
use std::sync::Weak;

const TEXT_LIMIT: usize = 16_384;

#[derive(Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Phase {
    Starting,
    Running,
    Stopping,
    Completed,
    Failed,
    Cancelled,
    Interrupted,
}

#[derive(Clone, Serialize)]
pub(super) struct Patch {
    pub artifact: ArtifactRef,
    files: Vec<String>,
    additions: u64,
    deletions: u64,
    preview: String,
    preview_truncated: bool,
}

#[derive(Clone, Serialize)]
struct Prompt {
    revision: u64,
    #[serde(flatten)]
    body: EventBody,
}

impl Prompt {
    fn approval(&self, id: ApprovalId) -> bool {
        matches!(self.body, EventBody::ApprovalRequested { approval_id, .. } if approval_id == id)
    }

    fn question(&self, id: QuestionId) -> bool {
        matches!(self.body, EventBody::QuestionAsked { question_id, .. } if question_id == id)
    }
}

#[derive(Clone, Serialize)]
pub(crate) struct Progress {
    pub(super) id: AgentId,
    pub(super) task: Task,
    pub(super) phase: Phase,
    pub(super) session: Option<SessionId>,
    pub(super) run: Option<RunId>,
    pub(super) activity: String,
    pub(super) patch: Option<Patch>,
    pub(super) error: Option<String>,
    reply: String,
    tools: usize,
    approvals: Vec<Prompt>,
    questions: Vec<Prompt>,
}

impl Progress {
    pub(super) fn new(task: Task) -> Self {
        Self {
            id: AgentId::new(),
            task,
            phase: Phase::Starting,
            session: None,
            run: None,
            activity: "Connecting".into(),
            patch: None,
            error: None,
            reply: String::new(),
            tools: 0,
            approvals: vec![],
            questions: vec![],
        }
    }

    pub(super) fn terminal(&self) -> bool {
        !matches!(
            self.phase,
            Phase::Starting | Phase::Running | Phase::Stopping
        )
    }

    pub(super) fn finish(&mut self, phase: Phase, error: Option<String>) {
        self.phase = phase;
        self.error = error;
        self.approvals.clear();
        self.questions.clear();
        self.activity.clear();
    }

    pub(super) fn pending_approval(&self, id: ApprovalId, revision: u64) -> bool {
        self.approvals
            .iter()
            .any(|item| item.revision == revision && item.approval(id))
    }

    pub(super) fn pending_question(&self, id: QuestionId, revision: u64) -> bool {
        self.questions
            .iter()
            .any(|item| item.revision == revision && item.question(id))
    }

    fn complete(&mut self, disposition: RunDisposition) {
        match disposition {
            RunDisposition::Completed { summary } => {
                if let Some(text) = summary.filter(|s| !s.is_empty()) {
                    self.reply = text.chars().take(TEXT_LIMIT).collect();
                }
                self.finish(Phase::Completed, None);
            }
            RunDisposition::Cancelled { reason } => self.finish(Phase::Cancelled, reason),
            RunDisposition::Failed { reason, .. } => self.finish(Phase::Failed, Some(reason)),
            _ => self.finish(Phase::Interrupted, Some("Unknown run outcome".into())),
        }
    }

    // The same question ID can be reissued with different options. The
    // sequence is part of the decision so an older card cannot answer it.
    fn prompt(&mut self, body: EventBody, revision: u64) {
        match body {
            EventBody::ApprovalRequested { approval_id, .. } => {
                self.approvals.retain(|item| !item.approval(approval_id));
                self.approvals.push(Prompt { revision, body });
            }
            EventBody::ApprovalResolved { approval_id, .. } => {
                self.approvals.retain(|item| !item.approval(approval_id));
            }
            EventBody::QuestionAsked { question_id, .. } => {
                self.questions.retain(|item| !item.question(question_id));
                self.questions.push(Prompt { revision, body });
            }
            EventBody::QuestionResolved { question_id, .. } => {
                self.questions.retain(|item| !item.question(question_id));
            }
            _ => {}
        }
    }

    fn event(&mut self, body: EventBody, sequence: u64) {
        match body {
            EventBody::RunStarted { run_id, .. } => {
                self.run = Some(run_id);
                if self.phase == Phase::Starting {
                    self.phase = Phase::Running;
                }
                self.activity = "Preparing worktree".into();
            }
            EventBody::ModelStreamDelta {
                thought: false,
                text,
                ..
            } => {
                self.activity = "Responding".into();
                self.reply.push_str(&text);
                if self.reply.len() > TEXT_LIMIT {
                    let start = self.reply.ceil_char_boundary(self.reply.len() - TEXT_LIMIT);
                    self.reply.drain(..start);
                }
            }
            EventBody::ToolStarted { tool, label, .. } => {
                self.tools += 1;
                self.activity = label.unwrap_or(tool);
            }
            EventBody::ToolUpdated {
                label: Some(label), ..
            } => self.activity = label,
            EventBody::ToolCompleted { .. } => self.activity = "Working".into(),
            EventBody::ModelRetrying { message, .. } => {
                self.activity = format!("Retrying · {message}")
            }
            EventBody::PatchProposed {
                artifact,
                files,
                additions,
                deletions,
                preview,
                preview_truncated,
                ..
            } => {
                self.patch = Some(Patch {
                    artifact,
                    files,
                    additions,
                    deletions,
                    preview,
                    preview_truncated,
                });
            }
            EventBody::RunCompleted { disposition, .. } => self.complete(disposition),
            other => self.prompt(other, sequence),
        }
    }
}

pub(super) struct Sink(pub Weak<Job>);

impl FrameSink for Sink {
    fn emit(&self, frame: DaemonFrame) {
        let Some(job) = self.0.upgrade() else { return };
        let mut view = job.view();
        if view.terminal() {
            return;
        }
        match frame {
            DaemonFrame::Event { session_id, event } => {
                if session_id.zip(view.session).is_some_and(|(a, b)| a != b) {
                    return;
                }
                view.session = session_id.or(view.session);
                view.event(event.body, event.sequence);
            }
            DaemonFrame::Disconnected { reason } => view.finish(Phase::Interrupted, Some(reason)),
            _ => return,
        }
        if view.terminal() || view.phase == Phase::Stopping {
            job.wake.notify_one();
        }
    }
}
