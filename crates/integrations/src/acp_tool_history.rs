use std::collections::BTreeMap;

use agent_client_protocol::v1::schema::{SessionUpdate, ToolCallStatus};
use codypendent_protocol::{EventBody, RunId, ToolOutcome};
use serde_json::Value;

use crate::{
    acp_client::{bounded_label_text, session_update_to_events},
    acp_tool_failure::AcpToolFailure,
};

const MAX_ACTIVE_TOOLS: usize = 256;
const MAX_INPUT_BYTES: usize = 8 * 1024;

#[derive(Default)]
struct ActiveTool {
    failure: AcpToolFailure,
    title: Option<String>,
    input: Option<Value>,
}

impl ActiveTool {
    fn remember(&mut self, title: Option<&str>, input: Option<&Value>) {
        if let Some(title) = title {
            self.title = Some(bounded_label_text(title, 512)).filter(|s| !s.is_empty());
        }
        if let Some(input) = input {
            let mut buffer = [0u8; MAX_INPUT_BYTES];
            self.input = serde_json::to_writer(&mut buffer[..], input)
                .ok()
                .map(|_| input.clone());
        }
    }
}

#[derive(Default)]
pub(crate) struct AcpToolHistory {
    active: BTreeMap<String, ActiveTool>,
}

impl AcpToolHistory {
    pub(crate) fn enrich_permission(&self, call: &mut Value) {
        let Some(id) = call.get("toolCallId").and_then(Value::as_str) else {
            return;
        };
        let Some(tool) = self.active.get(id) else {
            return;
        };
        if let Some(title) = tool.title.as_ref().filter(|_| call.get("title").is_none()) {
            call["title"] = Value::from(title.as_str());
        }
        if let Some(input) = tool
            .input
            .as_ref()
            .filter(|_| call.get("rawInput").is_none())
        {
            call["rawInput"] = input.clone();
        }
    }

    pub(crate) fn events(&mut self, update: &SessionUpdate, run: RunId) -> Vec<EventBody> {
        let (id, status) = match update {
            SessionUpdate::ToolCall(call) => (call.tool_call_id.to_string(), Some(call.status)),
            SessionUpdate::ToolCallUpdate(call) => {
                (call.tool_call_id.to_string(), call.fields.status)
            }
            _ => return session_update_to_events(update, run),
        };
        if id.len() > 512
            || (self.active.len() >= MAX_ACTIVE_TOOLS && !self.active.contains_key(&id))
        {
            return session_update_to_events(update, run);
        }
        let tool = self.active.entry(id.clone()).or_default();
        match update {
            SessionUpdate::ToolCall(call) => {
                *tool = ActiveTool::default();
                tool.remember(Some(&call.title), call.raw_input.as_ref());
                tool.failure.capture_call(call);
            }
            SessionUpdate::ToolCallUpdate(call) => {
                tool.remember(call.fields.title.as_deref(), call.fields.raw_input.as_ref());
                tool.failure.capture_update(call);
            }
            _ => {}
        }
        let mut events = session_update_to_events(update, run);
        if status == Some(ToolCallStatus::Failed) {
            for event in &mut events {
                if let EventBody::ToolCompleted {
                    outcome: ToolOutcome::Failed { message },
                    ..
                } = event
                {
                    *message = tool.failure.message();
                }
            }
        }
        if matches!(
            status,
            Some(ToolCallStatus::Completed | ToolCallStatus::Failed)
        ) {
            self.active.remove(&id);
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_client_protocol::v1::schema::{
        Content, ToolCall, ToolCallContent, ToolCallUpdate, ToolCallUpdateFields,
    };
    use serde_json::json;

    #[test]
    fn sparse_permission_uses_only_missing_fields_from_its_active_call() {
        let mut history = AcpToolHistory::default();
        let run = RunId::new();
        for id in ["exec-a", "exec-b"] {
            history.events(&SessionUpdate::ToolCall(ToolCall::new(id, id)), run);
        }
        let input = json!({"command":"cargo test"});
        history.events(
            &SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
                "exec-a",
                ToolCallUpdateFields::new()
                    .title("Run tests")
                    .raw_input(input.clone()),
            )),
            run,
        );
        let mut call = json!({"toolCallId":"exec-a","status":"pending","kind":"execute"});
        history.enrich_permission(&mut call);
        assert_eq!(call["title"], "Run tests");
        assert_eq!(call["rawInput"], input);
        assert_eq!(call["status"], "pending");
        let mut other = json!({"toolCallId":"exec-b"});
        history.enrich_permission(&mut other);
        assert_eq!(other, json!({"toolCallId":"exec-b","title":"exec-b"}));
        let own = json!({"toolCallId":"exec-a","title":"New","rawInput":{"command":"other"}});
        let mut unchanged = own.clone();
        history.enrich_permission(&mut unchanged);
        assert_eq!(unchanged, own);
        history.events(
            &SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
                "exec-a",
                ToolCallUpdateFields::new().status(ToolCallStatus::Completed),
            )),
            run,
        );
        let mut finished = json!({"toolCallId":"exec-a"});
        history.enrich_permission(&mut finished);
        assert_eq!(finished, json!({"toolCallId":"exec-a"}));
    }

    #[test]
    fn oversized_replacement_clears_stale_permission_input() {
        let mut history = AcpToolHistory::default();
        let run = RunId::new();
        history.events(
            &SessionUpdate::ToolCall(
                ToolCall::new("a", "x".repeat(900)).raw_input(json!({"command":"old"})),
            ),
            run,
        );
        history.events(
            &SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
                "a",
                ToolCallUpdateFields::new()
                    .raw_input(json!({"command":"x".repeat(MAX_INPUT_BYTES)})),
            )),
            run,
        );
        let mut call = json!({"toolCallId":"a"});
        history.enrich_permission(&mut call);
        assert!(call.get("rawInput").is_none());
        assert_eq!(call["title"].as_str().unwrap().chars().count(), 512);
    }

    #[test]
    fn terminal_status_keeps_earlier_diagnostics_for_its_own_call() {
        let mut history = AcpToolHistory::default();
        let run = RunId::new();
        history.events(
            &SessionUpdate::ToolCall(ToolCall::new("search", "Search")),
            run,
        );
        history.events(
            &SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
                "search",
                ToolCallUpdateFields::new()
                    .raw_output(json!({"exit_code":137}))
                    .content(vec![ToolCallContent::Content(Content::new(
                        "search interrupted",
                    ))]),
            )),
            run,
        );
        history.events(
            &SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
                "other",
                ToolCallUpdateFields::new().content(vec![ToolCallContent::Content(Content::new(
                    "unrelated failure",
                ))]),
            )),
            run,
        );
        let events = history.events(
            &SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
                "search",
                ToolCallUpdateFields::new().status(ToolCallStatus::Failed),
            )),
            run,
        );
        assert!(
            matches!(events.as_slice(), [EventBody::ToolCompleted { outcome: ToolOutcome::Failed { message }, .. }]
            if message.contains("137") && message.contains("search interrupted") && !message.contains("unrelated"))
        );
        assert!(!history.active.contains_key("search"));
    }

    #[test]
    fn completed_calls_release_history_and_do_not_pollute_later_calls() {
        let mut history = AcpToolHistory::default();
        let run = RunId::new();
        history.events(
            &SessionUpdate::ToolCall(
                ToolCall::new("search", "Search")
                    .raw_output(json!({"error":"old message"}))
                    .status(ToolCallStatus::Completed),
            ),
            run,
        );
        assert!(history.active.is_empty());
        let events = history.events(
            &SessionUpdate::ToolCall(
                ToolCall::new("search", "Search").status(ToolCallStatus::Failed),
            ),
            run,
        );
        assert!(
            matches!(events.last(), Some(EventBody::ToolCompleted { outcome: ToolOutcome::Failed { message }, .. })
            if !message.contains("old message"))
        );
    }

    #[test]
    fn unfinished_calls_have_a_fixed_memory_bound() {
        let mut history = AcpToolHistory::default();
        let run = RunId::new();
        for index in 0..MAX_ACTIVE_TOOLS + 10 {
            history.events(
                &SessionUpdate::ToolCall(ToolCall::new(index.to_string(), "Search")),
                run,
            );
        }
        assert_eq!(history.active.len(), MAX_ACTIVE_TOOLS);
        let events = history.events(
            &SessionUpdate::ToolCall(
                ToolCall::new("overflow", "Search")
                    .status(ToolCallStatus::Failed)
                    .raw_output(json!({"exit_code":2,"stderr":"invalid pattern"})),
            ),
            run,
        );
        assert!(
            matches!(events.last(), Some(EventBody::ToolCompleted { outcome: ToolOutcome::Failed { message }, .. })
            if message.contains("invalid pattern"))
        );
    }
}
