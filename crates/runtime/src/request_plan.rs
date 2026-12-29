//! Shared route estimate and request planner. Policy projection happens before
//! selection. A profile may change presentation, never the dispatch boundary.
use super::*;
use codypendent_routing::{EditProtocol, ModelExecutionProfile};

pub fn output_reserve(mode: AgentMode) -> u64 {
    if mode == AgentMode::Build {
        4_000
    } else {
        1_000
    }
}

/// Before choosing a model, use the mode's common schemas and complete seed.
/// Per-model extras, dynamic tools, feedback and live images are metered again
/// immediately before dispatch, including after any switch.
pub fn seed_tokens(
    mode: AgentMode,
    objective: &str,
    prior: &[TurnItem],
    instructions: Option<&str>,
    root: &std::path::Path,
) -> u64 {
    let overlay = mode_overlay(mode);
    let tools: Vec<_> = static_tool_definitions()
        .into_iter()
        .filter(|t| {
            ALWAYS_ADVERTISED_TOOLS.contains(&t.name.as_str())
                && match t.name.as_str() {
                    WriteFile::NAME | EditFile::NAME | ApplyPatch::NAME => overlay.write_allowed,
                    Shell::NAME => overlay.command_allowed,
                    _ => true,
                }
        })
        .collect();
    let names = tools.iter().map(|t| t.name.clone()).collect::<Vec<_>>();
    let mut guidance = crate::agent_guidance::run_scope(root, root, root, &names);
    crate::background_skills::append(
        &mut guidance,
        mode,
        objective,
        classify_objective(mode, objective).class,
        &names,
    );
    let seed = [
        TurnItem::Steering(guidance),
        TurnItem::Objective(match mode_seed_instruction(mode) {
            Some(text) => format!("{text}\n\n{objective}"),
            None => objective.into(),
        }),
    ];
    (estimate_request_tokens_with_instructions(&seed, &tools, instructions)
        + estimate_context_tokens(prior))
    .max(256) as u64
}

#[derive(Clone, Default, Debug)]
pub struct ExecutionSettings {
    pub profile: Option<ModelExecutionProfile>,
    pub explicit_tools: bool,
    pub harness: Option<HarnessProfile>,
}

pub(super) struct Selection<'a> {
    pub mode: AgentMode,
    pub model: &'a str,
    pub objective: &'a str,
    pub settings: Option<&'a ExecutionSettings>,
    pub harness: HarnessProfile,
    pub last_open: Option<&'a str>,
}

impl Selection<'_> {
    fn profile(&self) -> Option<&ModelExecutionProfile> {
        self.settings?.profile.as_ref()
    }

    pub(super) fn edit_tool(&self) -> Option<&'static str> {
        if self.mode != AgentMode::Build || self.settings?.explicit_tools {
            return None;
        }
        match self.profile()?.edit_protocol {
            EditProtocol::WholeFile => Some(WriteFile::NAME),
            EditProtocol::StructuredPatch => Some(ApplyPatch::NAME),
            EditProtocol::ArchitectImplementer => None,
        }
    }

    fn explicit(&self, name: &str) -> bool {
        self.last_open == Some(name)
            || self
                .objective
                .split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '.' | '_' | '-'))
                .any(|word| word.trim_end_matches('.') == name)
    }

    /// Only trim if a profile requires it or the measured request would overflow.
    /// Preserve explicit requests, the discovery path and a usable edit method.
    pub(super) fn select(
        &self,
        tools: &mut Vec<ToolDefinition>,
        fits: impl Fn(&[ToolDefinition]) -> bool,
    ) {
        let count = self
            .profile()
            .filter(|_| !self.settings.is_some_and(|s| s.explicit_tools))
            .map_or(usize::MAX, |profile| profile.preferred_tool_count.max(1));
        let edit = self
            .edit_tool()
            .filter(|name| tools.iter().any(|t| t.name == *name));
        if let Some(edit) = edit {
            tools.retain(|t| {
                !matches!(t.name.as_str(), WriteFile::NAME | ApplyPatch::NAME)
                    || t.name == edit
                    || self.explicit(&t.name)
            });
        }
        if tools.len() <= count && fits(tools) {
            return;
        }
        let priority = [
            edit.unwrap_or(EditFile::NAME),
            SkillsSearch::NAME,
            ReadFile::NAME,
            Search::NAME,
            Shell::NAME,
            "repository.test",
            ArtifactRead::NAME,
            crate::tools::ProjectGraph::NAME,
            ListDirectory::NAME,
            EditFile::NAME,
        ];
        tools.sort_by_key(|tool| {
            (
                !self.explicit(&tool.name),
                priority
                    .iter()
                    .position(|&n| n == tool.name)
                    .unwrap_or(priority.len()),
            )
        });
        let required = tools
            .iter()
            .take_while(|t| self.explicit(&t.name))
            .count()
            .max(1);
        tools.truncate(count.max(required));
        // Avoid repeatedly serializing an unbounded MCP catalog one schema
        // at a time. The final assembled request is always measured again.
        if tools.len() > required && !fits(tools) {
            let (mut low, mut high) = (required, tools.len());
            while low + 1 < high {
                let count = low + (high - low) / 2;
                if fits(&tools[..count]) {
                    low = count;
                } else {
                    high = count;
                }
            }
            tools.truncate(low);
        }
    }

    pub(super) fn receipt(&self, tools: &[ToolDefinition]) -> Value {
        let edit = self
            .edit_tool()
            .filter(|name| tools.iter().any(|t| t.name == *name));
        let mut unsupported = Vec::new();
        if let Some(profile) = self.profile() {
            if profile.context_layout != "system-context-history" {
                unsupported.push("context_layout");
            }
            if profile.reasoning_budget.is_some() {
                unsupported.push("reasoning_budget");
            }
            if profile.schema_repair != codypendent_routing::SchemaRepairPolicy::Reprompt {
                unsupported.push("schema_repair");
            }
            if edit.is_none() {
                unsupported.push("edit_protocol");
            }
            if self.settings.is_some_and(|s| s.explicit_tools) {
                unsupported.push("preferred_tool_count");
            }
        }
        let schemas = tools
            .iter()
            .map(|t| (&t.name, &t.description, &t.parameters))
            .collect::<Vec<_>>();
        json!({"version":1,"model": self.model, "requested":self.profile(), "effective":{
            "schema_sha256":hash_json(&schemas), "explicit_tools":self.settings.is_some_and(|s|s.explicit_tools),
            "prompt":format!("{:?}",self.harness.prompt),"tool_mode":format!("{:?}",self.harness.tools),"meter":self.harness.meter,
            "tool_count":tools.len(),"tools":tools.iter().map(|t| &t.name).collect::<Vec<_>>(),"edit_tool":edit,
            "output_reserve":output_reserve(self.mode)}, "unsupported":unsupported})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct Recording {
        id: &'static str,
        window: u64,
        calls: Mutex<Vec<(usize, Vec<String>)>>,
    }
    impl Recording {
        fn new(id: &'static str, window: u64) -> Self {
            Self {
                id,
                window,
                calls: Mutex::default(),
            }
        }
    }
    #[async_trait]
    impl ModelDriver for Recording {
        fn model_id(&self) -> ModelId {
            ModelId(self.id.into())
        }
        fn context_window(&self) -> Option<u64> {
            Some(self.window)
        }
        async fn next_step(
            &self,
            transcript: &[TurnItem],
            tools: &[ToolDefinition],
            _: &mut dyn DeltaSink,
        ) -> anyhow::Result<StepOutcome> {
            self.calls.lock().unwrap().push((
                estimate_request_tokens(transcript, tools),
                tools.iter().map(|t| t.name.clone()).collect(),
            ));
            Ok(StepOutcome::unmeasured(ModelStep::Finish {
                summary: "done".into(),
            }))
        }
    }

    #[tokio::test]
    async fn short_followup_reserves_output_and_never_overflows() {
        let repo = tempfile::tempdir().unwrap();
        for oversized in [false, true] {
            let (runtime, _events, session) = super::super::tests::test_runtime();
            let mut prior = vec![
                TurnItem::ToolResult {
                    tool: ReadFile::NAME.into(),
                    output: "x".repeat(65536),
                    artifact: None
                };
                2
            ];
            if oversized {
                prior.push(TurnItem::Steering("keep ".repeat(10000)));
            }
            assert!(seed_tokens(AgentMode::Build, "continue", &prior, None, repo.path()) > 32768);
            let ctx = RunContext::new(
                session,
                RunId::new(),
                "continue",
                AgentMode::Build,
                repo.path(),
                repo.path(),
            )
            .with_prior(prior);
            let driver = Recording::new("small", 8192);
            let outcome = runtime
                .execute_run(&driver, ctx, CancellationToken::never())
                .await
                .unwrap();
            let calls = driver.calls.lock().unwrap();
            if calls.is_empty() {
                assert!(
                    matches!(outcome.disposition,RunDisposition::Failed{error:Some(e),..} if e.code=="run.context-capacity")
                );
            } else {
                assert!(!oversized);
                assert_eq!(calls.len(), 1);
                assert!(calls[0].0 <= 8192 - 4000);
            }
        }
    }

    #[tokio::test]
    async fn changing_only_the_budget_changes_only_advertised_tools() {
        let repo = tempfile::tempdir().unwrap();
        let driver = Recording::new("one", 65536);
        for count in [3, 5] {
            let (runtime, _events, session) = super::super::tests::test_runtime();
            let mut ctx = RunContext::new(
                session,
                RunId::new(),
                "read project",
                AgentMode::Build,
                repo.path(),
                repo.path(),
            );
            ctx.execution_profiles.insert(
                "one".into(),
                ExecutionSettings {
                    profile: Some(ModelExecutionProfile {
                        preferred_tool_count: count,
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            );
            runtime
                .execute_run(&driver, ctx, CancellationToken::never())
                .await
                .unwrap();
        }
        let calls = driver.calls.lock().unwrap();
        assert_eq!(calls[0].1.len(), 3);
        assert_eq!(calls[1].1.len(), 5);
        assert_eq!(calls[0].1, calls[1].1[..3]);
    }

    #[test]
    fn oversized_optional_schema_does_not_displace_explicit_reads() {
        let mut tools = static_tool_definitions();
        let required = ReadFile::NAME;
        let selection = Selection {
            model: "small",
            mode: AgentMode::Ask,
            objective: required,
            settings: None,
            harness: HarnessProfile::default(),
            last_open: None,
        };
        for tool in &mut tools {
            if tool.name != required {
                tool.parameters = json!({"description":"x".repeat(65536)});
            }
        }
        selection.select(&mut tools, |tools| {
            estimate_request_tokens(&[], tools) <= 7192
        });
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, required);
    }

    #[tokio::test]
    async fn retry_uses_its_own_executable_profile() {
        let repo = tempfile::tempdir().unwrap();
        let (runtime, _events, session) = super::super::tests::test_runtime();
        let mut ctx = RunContext::new(
            session,
            RunId::new(),
            "Run cargo test",
            AgentMode::Build,
            repo.path(),
            repo.path(),
        );
        struct Checkpoint;
        #[async_trait]
        impl TurnCheckpointer for Checkpoint {
            async fn checkpoint_turn(&self, _: u32) -> anyhow::Result<()> {
                Ok(())
            }
        }
        ctx = ctx.with_checkpointer(std::sync::Arc::new(Checkpoint));
        for (id, count, protocol) in [
            ("primary", 4, EditProtocol::WholeFile),
            ("retry", 6, EditProtocol::StructuredPatch),
        ] {
            ctx.execution_profiles.insert(
                id.into(),
                ExecutionSettings {
                    profile: Some(ModelExecutionProfile {
                        preferred_tool_count: count,
                        edit_protocol: protocol,
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            );
        }
        let first = Recording::new("primary", 65536);
        let retry = Recording::new("retry", 65536);
        runtime
            .execute_hosted_run(&first, ctx, CancellationToken::never(), Some(&retry))
            .await
            .unwrap();
        let primary = first.calls.lock().unwrap();
        let second = retry.calls.lock().unwrap();
        assert_eq!(primary[0].1.len(), 4);
        assert!(primary[0].1.iter().any(|name| name == WriteFile::NAME));
        assert_eq!(second[0].1.len(), 6);
        assert!(second[0].1.iter().any(|name| name == ApplyPatch::NAME));
    }
}
