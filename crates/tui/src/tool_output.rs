use codypendent_protocol::{ArtifactRef, RunId};

use crate::action::Intent;
use crate::state::{AppState, ToolStatus, TranscriptEntry};

pub const MAX_TOOL_OUTPUT_PREVIEW_BYTES: usize = 16 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolOutputPreviewData {
    pub text: String,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolOutputPreview {
    Loading { request_id: u64 },
    Ready(ToolOutputPreviewData),
    Failed(String),
}

pub fn supports_tool_output_preview(media_type: &str) -> bool {
    let mime = media_type.split(';').next().unwrap_or_default().trim();
    mime.starts_with("text/") || mime == "application/json"
}

pub(crate) fn request_selected(state: &mut AppState) {
    let index = state.fold_focus_run();
    let request_id = state.tool_output_request_id.wrapping_add(1);
    let Some(run) = state.runs.get_mut(index) else {
        return;
    };
    let Some(TranscriptEntry::Tool(card)) = run.transcript.get_mut(run.transcript_selected) else {
        return;
    };
    if !card.expanded || card.status != ToolStatus::Completed {
        return;
    }
    if matches!(
        card.output_preview,
        Some(ToolOutputPreview::Loading { .. } | ToolOutputPreview::Ready(_))
    ) {
        return;
    }
    let Some(artifact) = card
        .artifact
        .as_ref()
        .filter(|artifact| supports_tool_output_preview(&artifact.media_type))
    else {
        return;
    };
    card.output_preview = Some(ToolOutputPreview::Loading { request_id });
    state.tool_output_request_id = request_id;
    state.outbox.push(Intent::LoadToolOutputPreview {
        run_id: run.run_id,
        artifact: artifact.clone(),
        request_id,
    });
}

pub fn pending_tool_output_preview(
    state: &AppState,
    run_id: RunId,
    artifact: &ArtifactRef,
    request_id: u64,
) -> bool {
    state
        .runs
        .iter()
        .filter(|run| run.run_id == run_id)
        .any(|run| {
            run.transcript.iter().any(|entry| {
                matches!(entry,
                    TranscriptEntry::Tool(card) if card.artifact.as_ref() == Some(artifact)
                        && card.output_preview == Some(ToolOutputPreview::Loading { request_id })
                )
            })
        })
}

pub(crate) fn receive(
    state: &mut AppState,
    run_id: RunId,
    artifact: &ArtifactRef,
    request_id: u64,
    result: Result<ToolOutputPreviewData, String>,
) {
    let Some(run) = state.run_mut(run_id) else {
        return;
    };
    let card = run.transcript.iter_mut().find_map(|entry| match entry {
        TranscriptEntry::Tool(card)
            if card.artifact.as_ref() == Some(artifact)
                && card.output_preview == Some(ToolOutputPreview::Loading { request_id }) =>
        {
            Some(card)
        }
        _ => None,
    });
    let Some(card) = card else { return };
    card.output_preview = Some(match result {
        Ok(preview) => {
            let text = crate::remote_ui::sanitize_terminal_text(&preview.text);
            let truncated = preview.truncated || text.len() > MAX_TOOL_OUTPUT_PREVIEW_BYTES;
            ToolOutputPreview::Ready(ToolOutputPreviewData {
                text: bounded(text, MAX_TOOL_OUTPUT_PREVIEW_BYTES),
                truncated,
            })
        }
        Err(error) => ToolOutputPreview::Failed(bounded(
            crate::remote_ui::sanitize_terminal_text(&error),
            512,
        )),
    });
}

pub(crate) fn reset_pending(state: &mut AppState) {
    for run in &mut state.runs {
        for entry in &mut run.transcript {
            if let TranscriptEntry::Tool(card) = entry {
                if matches!(card.output_preview, Some(ToolOutputPreview::Loading { .. })) {
                    card.output_preview = None;
                }
            }
        }
    }
}

fn bounded(mut text: String, maximum: usize) -> String {
    let mut end = maximum.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    text
}
