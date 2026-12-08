use super::{estimate_context_tokens, ModelUsage, TurnItem};
use codypendent_protocol::UsageCoverage;

const LABEL: &str = "[Codypendent run meter]";

#[derive(Clone, Copy)]
pub(super) struct Snapshot {
    pub(super) context_window: Option<u64>,
    pub(super) usage: Option<ModelUsage>,
    pub(super) coverage: UsageCoverage,
    pub(super) remaining_secs: u64,
}

impl Snapshot {
    fn describe(&self, estimated_tokens: usize) -> String {
        let context = self.context_window.filter(|&limit| limit > 0).map_or_else(
            || format!("~{estimated_tokens} tokens (window unavailable)"),
            |limit| format!("~{estimated_tokens}/{limit} tokens"),
        );
        let usage = self.usage.unwrap_or_default();
        let known = self.coverage;
        let attempts = known.requests.saturating_add(known.unmeasured_retries);
        let input = subtotal(
            usage.prompt_tokens.map(|n| n.to_string()),
            known.prompt_requests,
            attempts,
        );
        let output = subtotal(
            usage.completion_tokens.map(|n| n.to_string()),
            known.completion_requests,
            attempts,
        );
        let cost = subtotal(
            usage
                .cost_micros
                .map(|micros| format!("USD {}.{:06}", micros / 1_000_000, micros % 1_000_000)),
            known.cost_requests,
            attempts,
        );
        format!(
            "{LABEL} Context {context} | Observed tokens {input} in, {output} out | Estimated spend subtotal {cost} | {}s left in run budget",
            self.remaining_secs
        )
    }
}

fn subtotal(value: Option<String>, covered: u64, attempts: u64) -> String {
    match value {
        Some(value) if covered < attempts => format!("{value} ({covered}/{attempts} attempts)"),
        Some(value) => value,
        None => "unavailable".into(),
    }
}

pub(super) struct RequestSize {
    pub(super) estimated: usize,
    pub(super) footer_tokens: usize,
    pub(super) footer: Option<TurnItem>,
}

impl RequestSize {
    pub(super) fn measure(base_tokens: usize, snapshot: Option<Snapshot>) -> Self {
        let Some(snapshot) = snapshot else {
            return Self {
                estimated: base_tokens,
                footer_tokens: 0,
                footer: None,
            };
        };
        let mut estimated_tokens = base_tokens;
        loop {
            let footer = TurnItem::Steering(snapshot.describe(estimated_tokens));
            let footer_tokens = estimate_context_tokens(std::slice::from_ref(&footer));
            let estimated = base_tokens.saturating_add(footer_tokens);
            if estimated == estimated_tokens {
                return Self {
                    estimated,
                    footer_tokens,
                    footer: Some(footer),
                };
            }
            estimated_tokens = estimated;
        }
    }
}

pub(super) struct RequestTranscript<'a> {
    transcript: &'a mut Vec<TurnItem>,
    original_len: usize,
}

impl<'a> RequestTranscript<'a> {
    pub(super) fn new(transcript: &'a mut Vec<TurnItem>, meter: Option<TurnItem>) -> Self {
        let original_len = transcript.len();
        transcript.extend(meter);
        Self {
            transcript,
            original_len,
        }
    }

    pub(super) fn items(&self) -> &[TurnItem] {
        self.transcript
    }
}

impl Drop for RequestTranscript<'_> {
    fn drop(&mut self) {
        self.transcript.truncate(self.original_len);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::{
        tests::test_runtime, CancellationToken, DeltaSink, ModelDriver, ModelStep, RunContext,
        ScriptedDriver, StepOutcome, ToolDefinition,
    };
    use async_trait::async_trait;
    use codypendent_protocol::{AgentMode, ModelId, RunId};
    use serde_json::json;
    use std::sync::Mutex;

    #[test]
    fn footer_accounts_for_itself_and_distinguishes_incomplete_measurements() {
        let snapshot = Snapshot {
            context_window: None,
            usage: Some(ModelUsage {
                prompt_tokens: Some(200),
                completion_tokens: None,
                cost_micros: Some(0),
            }),
            coverage: UsageCoverage {
                requests: 2,
                prompt_requests: 2,
                cost_requests: 1,
                unmeasured_retries: 1,
                ..UsageCoverage::default()
            },
            remaining_secs: 8,
        };
        let measured = RequestSize::measure(999, Some(snapshot));
        assert_eq!(measured.estimated, 999 + measured.footer_tokens);
        assert!(matches!(&measured.footer, Some(TurnItem::Steering(text))
            if text.contains(&format!("~{} tokens (window unavailable)", measured.estimated))
                && text.contains("200 (2/3 attempts) in, unavailable out")
                && text.contains("USD 0.000000 (1/3 attempts)")
                && text.ends_with("8s left in run budget")));
        assert!(RequestSize::measure(999, None).footer.is_none());
    }

    #[test]
    fn request_projection_preserves_tool_pairs_and_restores_the_transcript() {
        let mut transcript = vec![
            TurnItem::Objective("read file".into()),
            TurnItem::ToolCall {
                tool: "workspace.read_file".into(),
                args: json!({"path": "src/lib.rs"}),
            },
            TurnItem::ToolResult {
                tool: "workspace.read_file".into(),
                output: "result".into(),
                artifact: None,
            },
        ];
        let original = serde_json::to_value(&transcript).unwrap();
        {
            let request =
                RequestTranscript::new(&mut transcript, Some(TurnItem::Steering(LABEL.into())));
            let (meter, body) = request.items().split_last().unwrap();
            assert_eq!(serde_json::to_value(body).unwrap(), original);
            assert!(matches!(meter, TurnItem::Steering(text) if text == LABEL));
        }
        assert_eq!(serde_json::to_value(&transcript).unwrap(), original);
    }

    struct Capture {
        inner: ScriptedDriver,
        requests: Mutex<Vec<Vec<TurnItem>>>,
    }

    #[async_trait]
    impl ModelDriver for Capture {
        fn model_id(&self) -> ModelId {
            self.inner.model_id()
        }

        fn context_window(&self) -> Option<u64> {
            self.inner.context_window()
        }

        async fn next_step(
            &self,
            transcript: &[TurnItem],
            tools: &[ToolDefinition],
            sink: &mut dyn DeltaSink,
        ) -> anyhow::Result<StepOutcome> {
            self.requests.lock().unwrap().push(transcript.to_vec());
            self.inner.next_step(transcript, tools, sink).await
        }
    }

    #[tokio::test]
    async fn runtime_refreshes_the_meter_only_for_enabled_model_requests() {
        for enabled in [false, true] {
            let (runtime, mut events, session_id) = test_runtime();
            let repo = tempfile::tempdir().unwrap();
            let mut run = RunContext::new(
                session_id,
                RunId::new(),
                "report the result",
                AgentMode::Ask,
                repo.path(),
                repo.path(),
            );
            run.harness_profile.meter = enabled;
            let capture = Capture {
                inner: ScriptedDriver::new(vec![
                    ModelStep::Say("first response".into()),
                    ModelStep::Finish {
                        summary: "finished".into(),
                    },
                ])
                .with_context_window(100_000)
                .with_usage(ModelUsage {
                    prompt_tokens: Some(13),
                    completion_tokens: Some(7),
                    cost_micros: None,
                }),
                requests: Mutex::new(Vec::new()),
            };
            runtime
                .execute_run(&capture, run, CancellationToken::never())
                .await
                .unwrap();
            let requests = capture.requests.into_inner().unwrap();
            assert_eq!(requests.len(), 2);
            for (turn, items) in requests.iter().enumerate() {
                let footer = items
                    .iter()
                    .filter_map(|item| match item {
                        TurnItem::Steering(text) if text.starts_with(LABEL) => Some(text),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                assert_eq!(footer.len(), usize::from(enabled));
                if let Some(footer) = footer.first() {
                    let expected = ["unavailable in, unavailable out", "13 in, 7 out"][turn];
                    assert!(footer.contains(expected) && footer.contains("/100000 tokens"));
                }
            }
            while let Ok(event) = events.try_recv() {
                assert!(!serde_json::to_string(&event).unwrap().contains(LABEL));
            }
        }
    }
}
