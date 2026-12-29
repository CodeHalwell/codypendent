use super::*;
use crate::harness_profile::HarnessTools;
use crate::tools::{
    RegistryCard, RegistrySearchOutcome, SkillsSearchInput, ToolSchema, SEARCH_CARD_LIMIT,
};

const ON_DEMAND_CORE: &[&str] = &[
    crate::tools::ProjectGraph::NAME,
    ListDirectory::NAME,
    ReadFile::NAME,
    READ_FILES,
    Search::NAME,
    EditFile::NAME,
    WriteFile::NAME,
    Shell::NAME,
    browser::NAME,
    RepositoryTest::NAME,
    ArtifactRead::NAME,
    SkillsSearch::NAME,
    AskUser::NAME,
    PlanEnter::NAME,
    PlanExit::NAME,
];

fn live_application_tool(name: &str) -> bool {
    name.starts_with("desktop.") || name == DESKTOP_RENDER
}

pub(super) fn requested_open(tool: &str, args: &Value) -> Option<String> {
    if tool != SkillsSearch::NAME {
        return None;
    }
    parse_skills_search(args).ok()?.open
}

impl FrameworkAgentRuntime {
    pub(super) fn select_on_demand_tools(
        &self,
        run: &RunContext,
    ) -> (Option<Vec<String>>, Option<Vec<String>>) {
        let named = run
            .objective
            .split(|ch: char| !ch.is_ascii_alphanumeric() && !matches!(ch, '.' | '_' | '-'))
            .map(|word| word.trim_end_matches('.'))
            .collect::<std::collections::HashSet<_>>();
        let (mcp, builtin) = self
            .offered_tool_names(run)
            .into_iter()
            .filter(|name| ON_DEMAND_CORE.contains(&name.as_str()) || named.contains(name.as_str()))
            .partition(|name| name.starts_with("mcp."));
        (Some(mcp), Some(builtin))
    }

    /// Declarations are local metadata, never a permission grant. Live host and
    /// generated tools compete in the same funnel as the static built-ins.
    pub(super) fn available_tool_definitions(&self, run: &RunContext) -> Vec<ToolDefinition> {
        let offered = self.offered_tool_names(run);
        let mut catalog = static_tool_definitions();
        if let Some(desktop) = &self.desktop_tools {
            catalog.extend(desktop.definitions(run.session_id));
        }
        catalog.retain(|tool| offered.contains(&tool.name));
        catalog
    }

    pub(super) async fn rank_tool_cards(
        &self,
        text: &str,
        catalog: &[ToolDefinition],
        names: &[String],
        limit: usize,
    ) -> Result<Vec<codypendent_knowledge::ToolCard>, codypendent_knowledge::RetrievalError> {
        let items = builtin_registry_items(names, catalog);
        rank_catalog(text, &items, limit, self.semantic_embedder.as_deref()).await
    }

    pub(super) fn available_mcp_tool_definitions(&self, offered: &[String]) -> Vec<ToolDefinition> {
        use agent_framework_core::tools::{ApprovalMode, ToolKind};

        self.mcp
            .iter()
            .flat_map(|bridge| bridge.offered_tools())
            .filter_map(|info| {
                let name = format!("mcp.{}.{}", info.server, info.name);
                offered.contains(&name).then(|| ToolDefinition {
                    name,
                    description: info.description,
                    parameters: info.input_schema,
                    kind: ToolKind::Function,
                    approval_mode: ApprovalMode::NeverRequire,
                    executor: None,
                })
            })
            .collect()
    }

    fn on_demand_catalog(&self, run: &RunContext) -> Vec<ToolDefinition> {
        let mut catalog = self.available_tool_definitions(run);
        catalog.extend(self.available_mcp_tool_definitions(&self.offered_tool_names(run)));
        catalog
    }

    pub(super) async fn search_on_demand_tools(
        &self,
        run: &RunContext,
        input: &SkillsSearchInput,
    ) -> RegistrySearchOutcome {
        let catalog = self.on_demand_catalog(run);
        if let Some(tool) = catalog
            .iter()
            .find(|tool| Some(tool.name.as_str()) == input.open.as_deref())
        {
            return RegistrySearchOutcome {
                cards: vec![tool_card(&tool.name, &tool.description)],
                tool_schema: Some(ToolSchema {
                    name: tool.name.clone(),
                    parameters: tool.parameters.clone(),
                }),
                ..Default::default()
            };
        }

        let mut outcome = self.search_registered_skills(run, input).await;
        if outcome.document.is_some() {
            return outcome;
        }
        outcome.cards.truncate(SEARCH_CARD_LIMIT / 2);
        let remaining = SEARCH_CARD_LIMIT - outcome.cards.len();
        let names = catalog
            .iter()
            .map(|tool| tool.name.clone())
            .collect::<Vec<_>>();
        let items = builtin_registry_items(&names, &catalog);
        match rank_catalog(&input.query, &items, remaining, None).await {
            Ok(cards) => outcome.cards.extend(
                cards
                    .iter()
                    .map(|card| tool_card(&card.name, &card.summary)),
            ),
            Err(error) => warn_builtin_gate_degraded(&error.to_string()),
        }
        outcome
    }

    async fn search_registered_skills(
        &self,
        run: &RunContext,
        input: &SkillsSearchInput,
    ) -> RegistrySearchOutcome {
        let mut outcome = RegistrySearchOutcome::default();
        if let Some(registry) = &self.registry {
            let request = RegistrySearchRequest {
                query: &input.query,
                open: input.open.as_deref(),
                repository: run.repository_identity(),
            };
            match registry.search(request).await {
                Ok(found) => outcome = found,
                Err(_) => {
                    outcome.open_note = Some("The saved skill registry is unavailable.".into())
                }
            }
        }
        outcome.cards.retain(|card| card.kind != "tool");
        outcome.tool_schema = None;
        if input.open.is_some() && outcome.document.is_none() && outcome.open_note.is_none() {
            outcome.open_note = Some("The named tool or skill is unavailable in this run.".into());
        }
        outcome
    }

    /// A bounded search also sees the currently connected application's tool
    /// metadata; no global registry rows or full feature manifest are injected.
    pub(super) async fn augment_live_tool_discovery(
        &self,
        run: &RunContext,
        input: &SkillsSearchInput,
        outcome: &mut RegistrySearchOutcome,
    ) {
        let catalog = self.available_tool_definitions(run);
        if !catalog.iter().any(|tool| live_application_tool(&tool.name)) {
            return;
        }
        let names = catalog
            .iter()
            .map(|tool| tool.name.clone())
            .collect::<Vec<_>>();
        match self
            .rank_tool_cards(&input.query, &catalog, &names, SEARCH_CARD_LIMIT)
            .await
        {
            Ok(cards) => {
                let mut live = cards
                    .into_iter()
                    .filter(|card| live_application_tool(&card.name))
                    .map(|card| application_card(&card.name, &card.summary))
                    .collect::<Vec<_>>();
                live.extend(
                    outcome
                        .cards
                        .iter()
                        .filter(|card| !live_application_tool(&card.name))
                        .cloned(),
                );
                live.truncate(SEARCH_CARD_LIMIT);
                outcome.cards = live;
            }
            Err(error) => {
                warn_builtin_gate_degraded(&error.to_string());
                if input.open.is_none() {
                    outcome.open_note = Some("Live application tool search is unavailable; showing saved registry results.".into());
                }
            }
        }
        hydrate_live_schema(input.open.as_deref(), &catalog, outcome);
    }

    /// Explicit discovery makes the exact declaration available to the next
    /// provider request. The offered set, mode policy and wire decoder stay
    /// authoritative, including when optional registry storage is unavailable.
    pub(super) fn reveal_requested_tool(&self, run: &mut RunContext, name: Option<String>) {
        let Some(name) = name else {
            return;
        };
        if run.harness_profile.tools == HarnessTools::OnDemand {
            if self
                .on_demand_catalog(run)
                .iter()
                .any(|tool| tool.name == name)
            {
                let selection = if name.starts_with("mcp.") {
                    &mut run.mcp_advertised
                } else {
                    &mut run.tools_advertised
                };
                reveal(selection, name);
            }
            return;
        }
        if self.registry.is_some()
            && self
                .available_tool_definitions(run)
                .iter()
                .any(|tool| tool.name == name)
        {
            reveal(&mut run.tools_advertised, name);
        }
    }
}

async fn rank_catalog(
    text: &str,
    items: &[RegistryItem],
    limit: usize,
    embedder: Option<&dyn codypendent_knowledge::SemanticEmbedder>,
) -> Result<Vec<codypendent_knowledge::ToolCard>, codypendent_knowledge::RetrievalError> {
    let (indexes, query_vector) =
        crate::tool_retrieval::tool_indexes(items, text, embedder).await?;
    let mut query = RetrievalQuery::new(text, vec![Scope::System], RiskClass::High);
    query.query_vector = query_vector;
    let config = RetrievalConfig {
        disclose_tools_min: limit,
        disclose_tools_max: limit,
        disclose_skills_min: 0,
        disclose_skills_max: 0,
        disclose_commands_max: 0,
        ..RetrievalConfig::default()
    };
    Ok(retrieve(items, &indexes, &query, &config)?.tools)
}

fn reveal(selection: &mut Option<Vec<String>>, name: String) {
    if let Some(selected) = selection
        .as_mut()
        .filter(|selected| !selected.contains(&name))
    {
        selected.push(name);
    }
}

fn tool_card(name: &str, summary: &str) -> RegistryCard {
    scoped_card(name, summary, "Uses the current run policy and approvals")
}

fn application_card(name: &str, summary: &str) -> RegistryCard {
    scoped_card(
        name,
        summary,
        "mcp:desktop (native policy and approval still apply)",
    )
}

fn scoped_card(name: &str, summary: &str, permission: &str) -> RegistryCard {
    let summary = sanitize_untrusted(
        format!("tool:{name}"),
        summary,
        codypendent_knowledge::ToolCard::MAX_SUMMARY_BYTES,
    )
    .text;
    RegistryCard {
        name: name.into(),
        kind: "tool".into(),
        summary,
        permissions: vec![permission.into()],
    }
}

fn hydrate_live_schema(
    name: Option<&str>,
    catalog: &[ToolDefinition],
    outcome: &mut RegistrySearchOutcome,
) {
    let Some(definition) = name.and_then(|name| {
        catalog
            .iter()
            .find(|tool| tool.name == name && live_application_tool(name))
    }) else {
        return;
    };
    let card = application_card(&definition.name, &definition.description);
    outcome
        .cards
        .retain(|existing| existing.name != definition.name);
    outcome.cards.insert(0, card);
    outcome.cards.truncate(SEARCH_CARD_LIMIT);
    outcome.tool_schema = Some(ToolSchema {
        name: definition.name.clone(),
        parameters: definition.parameters.clone(),
    });
    outcome.document = None;
    outcome.open_note = None;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::tests::test_runtime;

    struct EmptyRegistry;
    #[async_trait]
    impl RegistrySearch for EmptyRegistry {
        async fn search(
            &self,
            _: RegistrySearchRequest<'_>,
        ) -> Result<RegistrySearchOutcome, String> {
            Ok(RegistrySearchOutcome::default())
        }
    }

    fn host(name: &str, description: &str) -> DesktopTool {
        DesktopTool {
            name: name.into(),
            description: description.into(),
            parameters: json!({"type":"object","properties":{"view":{"type":"string"}},"required":["view"],"additionalProperties":false}),
            function_body: None,
            language: None,
            capabilities: vec![],
            version: 0,
        }
    }

    fn fixture() -> (
        tempfile::TempDir,
        FrameworkAgentRuntime,
        DesktopTools,
        RunContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        let desktop = DesktopTools::new(root.path().join("desktop"));
        let (runtime, _, session) = test_runtime();
        desktop.publish(session, json!({"view":"sessions"}), vec![
            host("desktop.navigate", "Navigate the desktop app settings page and change the visible workspace view."),
            host("desktop.getWorkspace", "Read the current desktop view, repository, model and run context."),
        ]).unwrap();
        let runtime = runtime
            .with_desktop_tools(desktop.clone())
            .with_registry_search(Arc::new(EmptyRegistry));
        let run = RunContext::new(
            session,
            RunId::new(),
            "Inspect git diff changes in source",
            AgentMode::Build,
            root.path(),
            root.path(),
        );
        (root, runtime, desktop, run)
    }

    const CONNECTED_TOOL: &str = "mcp.metrics.monthly_totals";

    struct MetricsMcp;

    #[async_trait]
    impl codypendent_integrations::mcp::McpBridge for MetricsMcp {
        fn offered_tools(&self) -> Vec<McpToolInfo> {
            vec![McpToolInfo {
                server: "metrics".into(),
                name: "monthly_totals".into(),
                description: "Get the monthly totals for a metric.".into(),
                input_schema: json!({"type":"object","properties":{"metric":{"type":"string"}}}),
            }]
        }

        async fn call_tool(
            &self,
            _: &str,
            _: &str,
            _: Value,
        ) -> Result<String, codypendent_integrations::mcp::McpError> {
            panic!("advertising and opening metadata must not invoke the server")
        }
    }

    fn choose_on_demand(runtime: &FrameworkAgentRuntime, run: &mut RunContext) {
        run.harness_profile.tools = HarnessTools::OnDemand;
        (run.mcp_advertised, run.tools_advertised) = runtime.select_on_demand_tools(run);
    }

    #[tokio::test]
    async fn on_demand_shortlist_retains_core_and_explicit_names_within_mode() {
        let (_root, runtime, _desktop, mut run) = fixture();
        let runtime = runtime.with_mcp(Arc::new(MetricsMcp));
        let current = runtime.advertised_tool_definitions(&run).len();
        choose_on_demand(&runtime, &mut run);
        let tools = runtime.advertised_tool_definitions(&run);
        assert!(tools.len() < current);
        for name in [
            ReadFile::NAME,
            EditFile::NAME,
            Shell::NAME,
            SkillsSearch::NAME,
        ] {
            assert!(tools.iter().any(|tool| tool.name == name), "{name}");
        }
        if cfg!(unix) {
            assert!(tools
                .iter()
                .any(|tool| tool.name == crate::tools::ProjectGraph::NAME));
        }
        for unused in [CONNECTED_TOOL, GitDiff::NAME, "desktop.navigate"] {
            assert!(!tools.iter().any(|tool| tool.name == unused), "{unused}");
        }

        run.objective = format!("Use `{CONNECTED_TOOL}`, git.diff and desktop.navigate.");
        choose_on_demand(&runtime, &mut run);
        let tools = runtime.advertised_tool_definitions(&run);
        for name in [CONNECTED_TOOL, GitDiff::NAME, "desktop.navigate"] {
            assert!(tools.iter().any(|tool| tool.name == name), "{name}");
        }

        run.mode = AgentMode::Ask;
        choose_on_demand(&runtime, &mut run);
        let tools = runtime.advertised_tool_definitions(&run);
        for denied in [
            CONNECTED_TOOL,
            EditFile::NAME,
            Shell::NAME,
            "desktop.navigate",
        ] {
            assert!(!tools.iter().any(|tool| tool.name == denied), "{denied}");
        }
    }

    #[tokio::test]
    async fn on_demand_opens_real_schemas_and_survives_a_missing_registry() {
        let (runtime, _, session) = test_runtime();
        let runtime = runtime.with_mcp(Arc::new(MetricsMcp));
        let root = tempfile::tempdir().unwrap();
        let mut run = RunContext::new(
            session,
            RunId::new(),
            "Summarise the project.",
            AgentMode::Build,
            root.path(),
            root.path(),
        );
        choose_on_demand(&runtime, &mut run);
        assert!(runtime
            .offered_tool_names(&run)
            .iter()
            .any(|name| name == SkillsSearch::NAME));
        let input = SkillsSearchInput {
            query: "monthly metric totals".into(),
            open: None,
        };
        let result = runtime.search_on_demand_tools(&run, &input).await;
        assert!(result.cards.iter().any(|card| card.name == CONNECTED_TOOL));
        for tool in [GitDiff::NAME, CONNECTED_TOOL] {
            let input = SkillsSearchInput {
                query: "find one tool".into(),
                open: Some(tool.into()),
            };
            let result = runtime.search_on_demand_tools(&run, &input).await;
            assert_eq!(result.tool_schema.as_ref().unwrap().name, tool);
            runtime.reveal_requested_tool(&mut run, input.open);
            let definitions = runtime.advertised_tool_definitions(&run);
            let definition = definitions
                .iter()
                .find(|definition| definition.name == tool)
                .unwrap();
            assert_eq!(
                definition.parameters,
                result.tool_schema.unwrap().parameters
            );
        }

        run.mode = AgentMode::Ask;
        choose_on_demand(&runtime, &mut run);
        let input = SkillsSearchInput {
            query: CONNECTED_TOOL.into(),
            open: Some(CONNECTED_TOOL.into()),
        };
        let result = runtime.search_on_demand_tools(&run, &input).await;
        assert!(result.tool_schema.is_none());
        assert!(!result.cards.iter().any(|card| card.name == CONNECTED_TOOL));
        runtime.reveal_requested_tool(&mut run, input.open);
        assert_eq!(run.mcp_advertised, Some(vec![]));
    }

    #[test]
    fn desktop_advertisement_obeys_selection_while_acp_catalog_keeps_its_scope() {
        let (_root, runtime, desktop, mut run) = fixture();
        let count = desktop.definitions(run.session_id).len();
        assert_eq!(count, 6);
        run.tools_advertised = Some(vec![]);
        assert!(runtime.advertised_tool_definitions(&run).is_empty());
        assert_eq!(
            runtime
                .application_tool_definitions(&run)
                .iter()
                .filter(|tool| live_application_tool(&tool.name))
                .count(),
            count
        );
        run.tools_advertised = Some(vec!["desktop.navigate".into()]);
        let actual = runtime.advertised_tool_definitions(&run);
        assert_eq!(actual.len(), 1);
        assert_eq!(actual[0].name, "desktop.navigate");
    }

    #[tokio::test]
    async fn explicitly_named_tools_survive_ranking_and_obey_the_mode() {
        let (_root, runtime, _desktop, mut run) = fixture();
        let runtime = runtime.with_builtin_top_k(1);
        run.objective =
            "Use desktop.navigate, desktop.getWorkspace and workspace.edit_file.".into();
        run.tools_advertised = runtime.select_builtin_tools(&run).await;
        let advertised = runtime.advertised_tool_definitions(&run);
        for name in ["desktop.navigate", "desktop.getWorkspace", EditFile::NAME] {
            assert!(advertised.iter().any(|t| t.name == name), "{name}");
        }
        run.mode = AgentMode::Ask;
        run.tools_advertised = runtime.select_builtin_tools(&run).await;
        assert!(runtime
            .advertised_tool_definitions(&run)
            .iter()
            .all(|t| t.name != EditFile::NAME));
    }

    #[cfg(all(unix, feature = "provider-openai"))]
    #[tokio::test]
    async fn project_graph_reaches_native_and_acp_agents_without_a_named_tool_or_index() {
        let (_root, runtime, _desktop, mut run) = fixture();
        let runtime = runtime.with_builtin_top_k(1);
        run.objective = "Fix the failing login test.".into();
        for mode in [
            AgentMode::Ask,
            AgentMode::Plan,
            AgentMode::Review,
            AgentMode::Build,
        ] {
            run.mode = mode;
            run.tools_advertised = runtime.select_builtin_tools(&run).await;
            let definitions = runtime.advertised_tool_definitions(&run);
            let name = crate::tools::ProjectGraph::NAME;
            assert!(definitions.iter().any(|tool| tool.name == name));
            assert!(runtime
                .application_tool_definitions(&run)
                .iter()
                .any(|tool| tool.name == name));
            for wire in [
                crate::tool_names::WireNames::Hosted,
                crate::tool_names::WireNames::Ollama,
            ] {
                let step = StepOutcome::unmeasured(ModelStep::CallTool {
                    tool: wire.name(name),
                    args: json!({}),
                });
                assert!(matches!(wire.decode_step(step, &definitions).step,
                    ModelStep::CallTool { tool, .. } if tool == name));
            }
        }
    }

    #[tokio::test]
    async fn coding_and_desktop_objectives_rank_the_complete_catalog() {
        let (_root, runtime, _desktop, mut run) = fixture();
        let runtime = runtime.with_builtin_top_k(1);
        let coding = runtime.select_builtin_tools(&run).await.unwrap();
        assert!(coding.iter().any(|name| name == "git.diff"));
        assert!(!coding.iter().any(|name| live_application_tool(name)));
        run.objective = "desktop.navigate: navigate the desktop app settings page and change visible workspace view".into();
        let app = runtime.select_builtin_tools(&run).await.unwrap();
        assert!(app.iter().any(|name| name == "desktop.navigate"));
        assert!(app.len() <= ALWAYS_ADVERTISED_TOOLS.len() + 1);
    }

    #[cfg(feature = "provider-openai")]
    #[tokio::test]
    async fn unregistered_live_tools_are_discovered_opened_and_exactly_decoded() {
        let (_root, runtime, desktop, mut run) = fixture();
        desktop.define(run.session_id, &json!({"name":"desktop.custom.paint",
            "description":"Paint desktop appearance","parameters":{"type":"object","properties":{"tone":{"type":"string"}},"required":["tone"]},
            "functionBody":"return args.tone;","language":"javascript","capabilities":[]})).unwrap();
        run.tools_advertised = Some(vec![]);
        let input = SkillsSearchInput {
            query: "Paint desktop appearance".into(),
            open: Some("desktop.custom.paint".into()),
        };
        let mut outcome = RegistrySearchOutcome::default();
        runtime
            .augment_live_tool_discovery(&run, &input, &mut outcome)
            .await;
        assert!(outcome.cards.len() <= SEARCH_CARD_LIMIT);
        assert!(outcome
            .cards
            .iter()
            .any(|card| card.name == "desktop.custom.paint"));
        let schema = outcome.tool_schema.unwrap();
        assert_eq!(schema.name, "desktop.custom.paint");
        assert!(schema.parameters["properties"]["tone"].is_object());
        runtime.reveal_requested_tool(&mut run, input.open);
        let definitions = runtime.advertised_tool_definitions(&run);
        assert_eq!(definitions.len(), 1);
        let request = StepOutcome::unmeasured(ModelStep::CallTool {
            tool: crate::tool_names::encode("desktop.custom.paint"),
            args: json!({"tone":"dark"}),
        });
        assert!(
            matches!(crate::tool_names::WireNames::Hosted.decode_step(request, &definitions).step,
            ModelStep::CallTool { tool, .. } if tool == "desktop.custom.paint")
        );
        let forged = StepOutcome::unmeasured(ModelStep::CallTool {
            tool: "cpd_desktop_custom_paint".into(),
            args: json!({}),
        });
        assert!(
            matches!(crate::tool_names::WireNames::Hosted.decode_step(forged, &definitions).step,
            ModelStep::CallTool { tool, .. } if tool == "cpd_desktop_custom_paint")
        );
    }

    #[tokio::test]
    async fn live_metadata_never_widens_a_read_only_mode() {
        let (_root, runtime, _desktop, mut run) = fixture();
        run.mode = AgentMode::Ask;
        run.tools_advertised = Some(vec![]);
        let input = SkillsSearchInput {
            query: "Navigate desktop".into(),
            open: Some("desktop.navigate".into()),
        };
        let mut outcome = RegistrySearchOutcome::default();
        runtime
            .augment_live_tool_discovery(&run, &input, &mut outcome)
            .await;
        assert!(outcome.tool_schema.is_none());
        runtime.reveal_requested_tool(&mut run, input.open);
        assert!(!runtime
            .offered_tool_names(&run)
            .iter()
            .any(|name| live_application_tool(name)));
        assert!(runtime.advertised_tool_definitions(&run).is_empty());
    }

    struct DiscoveryDriver(Mutex<usize>);

    #[async_trait]
    impl ModelDriver for DiscoveryDriver {
        fn model_id(&self) -> ModelId {
            ModelId("catalog-fixture".into())
        }
        async fn next_step(
            &self,
            _: &[TurnItem],
            tools: &[ToolDefinition],
            _: &mut dyn DeltaSink,
        ) -> anyhow::Result<StepOutcome> {
            let mut step = self.0.lock().unwrap();
            let opened = tools.iter().any(|tool| tool.name == "desktop.navigate");
            let next = if *step == 0 {
                assert!(!opened);
                ModelStep::CallTool {
                    tool: SkillsSearch::NAME.into(),
                    args: json!({"query":"desktop.navigate","open":"desktop.navigate"}),
                }
            } else {
                assert!(
                    opened,
                    "explicit metadata discovery must hydrate the next provider request"
                );
                ModelStep::Finish {
                    summary: "metadata available".into(),
                }
            };
            *step += 1;
            Ok(StepOutcome::unmeasured(next))
        }
    }

    #[tokio::test]
    async fn a_real_agent_loop_hydrates_unranked_tools_after_safe_discovery() {
        let (_root, runtime, _desktop, run) = fixture();
        let driver = DiscoveryDriver(Mutex::new(0));
        let outcome = runtime
            .with_builtin_top_k(1)
            .execute_run(&driver, run, CancellationToken::never())
            .await
            .unwrap();
        assert!(matches!(
            outcome.disposition,
            RunDisposition::Completed { .. }
        ));
        assert_eq!(*driver.0.lock().unwrap(), 2);
    }

    #[tokio::test]
    async fn a_real_on_demand_loop_adds_opened_tools_to_the_next_request() {
        let (_root, runtime, _desktop, mut run) = fixture();
        choose_on_demand(&runtime, &mut run);
        let driver = DiscoveryDriver(Mutex::new(0));
        let outcome = runtime
            .execute_run(&driver, run, CancellationToken::never())
            .await
            .unwrap();
        assert!(matches!(
            outcome.disposition,
            RunDisposition::Completed { .. }
        ));
        assert_eq!(*driver.0.lock().unwrap(), 2);
    }

    #[tokio::test]
    async fn no_desktop_manifest_keeps_the_existing_static_selection() {
        let root = tempfile::tempdir().unwrap();
        let desktop = DesktopTools::new(root.path().join("no-manifest"));
        let (runtime, _, session) = test_runtime();
        let runtime = runtime
            .with_desktop_tools(desktop)
            .with_registry_search(Arc::new(EmptyRegistry));
        let run = RunContext::new(
            session,
            RunId::new(),
            "Inspect git diff changes",
            AgentMode::Build,
            root.path(),
            root.path(),
        );
        let offered = runtime.offered_tool_names(&run);
        let catalog = runtime.available_tool_definitions(&run);
        let expected = static_tool_definitions()
            .into_iter()
            .filter(|tool| offered.contains(&tool.name))
            .collect::<Vec<_>>();
        assert_eq!(
            catalog.iter().map(|tool| &tool.name).collect::<Vec<_>>(),
            expected.iter().map(|tool| &tool.name).collect::<Vec<_>>()
        );
        let floor = ALWAYS_ADVERTISED_TOOLS
            .iter()
            .map(|name| (*name).to_string())
            .filter(|name| offered.contains(name))
            .collect::<Vec<_>>();
        let names = offered
            .into_iter()
            .filter(|name| !floor.contains(name))
            .collect::<Vec<_>>();
        if catalog.len() > floor.len() + runtime.builtin_top_k {
            let cards = runtime
                .rank_tool_cards(
                    &retrieval_query_text(&run),
                    &static_tool_definitions(),
                    &names,
                    runtime.builtin_top_k,
                )
                .await
                .unwrap();
            let mut legacy = floor;
            legacy.extend(cards.into_iter().map(|card| card.name));
            assert_eq!(runtime.select_builtin_tools(&run).await, Some(legacy));
        } else {
            assert!(runtime.select_builtin_tools(&run).await.is_none());
        }
        let mut outcome = RegistrySearchOutcome::default();
        runtime
            .augment_live_tool_discovery(
                &run,
                &SkillsSearchInput {
                    query: "desktop".into(),
                    open: None,
                },
                &mut outcome,
            )
            .await;
        assert_eq!(outcome, RegistrySearchOutcome::default());
    }
}
