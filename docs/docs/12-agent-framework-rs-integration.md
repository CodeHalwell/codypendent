# `agent-framework-rs` Integration

## Current integration

Codypendent's workspace and desktop lockfiles resolve the selected
[agent-framework-rs](https://github.com/CodeHalwell/agent-framework-rs/releases/tag/v0.18.1)
crates at 0.18.1. The workspace requires Rust 1.94. The integration has four entry points.

| Crate | Framework libraries | Responsibility |
| --- | --- | --- |
| runtime | core, openai, anthropic | Model and tool contracts, with provider dependencies gated by Cargo features |
| integrations | acp, sandbox | Provider presets, subscription billing exclusions, launch commands and Unix process ownership |
| codypendentd | router, learning | Hosted Auto subscription ranking and feedback aggregation |
| knowledge | code | Revision-checked queries over the authorised project index |

### Subscription agents

The installed registry chooses the executable and exact model. Hosted Auto
removes billing overrides from the inherited and registry-provided environment
before starting a subscription agent. Provider sign-in remains the responsibility
of each CLI. The existing Agent Client Protocol session driver owns streaming,
MCP handoff, exact permission options and the evidence used for verification.
Cancelling a prompt and closing the session precede process shutdown.
On macOS, Codypendent also tracks detached helpers by identity because a
helper can leave the process group. Windows retains hidden-console launch.

Hosted Auto ranks launchable models in the selected tier with the framework's
subscription-only policy. It reads the two bounded feedback histories for
the current data profile, task class and model into an in-memory learning
store. Replaying a run does not add another signal. A verified result carries
one point and a human rating carries two, in either direction. Unverified
results contribute nothing. Scores stay between −4 and +4. Existing model
skills and selection history remain on disk, including the deterministic
exploration schedule. The migration requires no history conversion.

A standalone Copilot monthly quota notice fails the run even when ACP
reports an ordinary end of turn. Hosted Auto skips that subscription
for 15 minutes on subsequent requests in the same data profile. Manual
selection remains available. The notice never counts as model feedback,
and Codypendent does not replay a potentially edited task automatically.

### Project queries

Call `graph.project` with `{"view":"symbols","query":"schedule"}`.
Use a returned `qualified_name` as the `query` for `references`. Pass the
returned `revision` as `at` with the same path scope to detect changed
content. On a stale revision, refresh the symbol search. The other views
are `dependencies` for inferred cross-file calls, `diagnostics` for the first
parser error in each file, and `search` for concept-ranked names. Check
`complete` and scan coverage before interpreting an empty result.
The syntax index cannot establish that every caller has been found.

## Ownership boundary

### Reuse directly

Codypendent should reuse:

- `ChatClient` and provider implementations;
- `Agent` / agent run abstractions;
- automatic function invocation;
- tool definitions and executors;
- middleware pipelines;
- `AgentSession`;
- `ContextProvider`;
- `Skill` and `SkillsProvider` concepts;
- compaction primitives;
- workflow builders and executors;
- checkpoint interfaces;
- HITL request/response;
- MCP and A2A integrations;
- tracing and OpenTelemetry conventions.

### Extend

Codypendent should extend:

- registry-backed semantic tool/skill selection;
- scoped and versioned skills;
- skill tests, scripts, provenance, and trust;
- durable SQLite checkpointing;
- event-ledger integration;
- worktree-aware workflow execution;
- model cost routing;
- structured artifact references;
- code graph and knowledge retrieval;
- product approvals and capability broker;
- session synchronization across clients.

### Keep outside the framework

The following are product/daemon concerns:

- TUI state;
- IDE clients;
- client protocol;
- daemon process discovery;
- Git worktree manager;
- GitHub App/webhooks;
- plugin installation;
- user scope and organization policy;
- local artifact store;
- UI themes;
- collaborative Docs Studio.

## Dependency strategy

Declare the individual framework crates in the root `[workspace.dependencies]`
table. Each consuming crate opts in with `workspace = true`. When upgrading,
resolve both `Cargo.lock` and `apps/desktop/src-tauri/Cargo.lock`. Keep the
router and learning libraries on the same version so their candidate and
task types agree.

## Runtime adapter

```rust
pub struct FrameworkAgentRuntime {
    models: ModelRegistry,
    tools: CodypendentToolRegistry,
    contexts: ContextProviderFactory,
    checkpoints: Arc<dyn CheckpointStorage>,
    trace_sink: Arc<dyn TraceSink>,
}
```

A run:

1. resolves the selected model profile;
2. constructs the framework client;
3. creates context providers;
4. supplies selected tools and skills;
5. wraps middleware for policy and tracing;
6. runs an agent or workflow;
7. translates framework events into daemon events;
8. persists artifacts and state.

## Skills integration

The framework `SkillsProvider` uses an in-memory set and progressive disclosure.

Codypendent should implement a compatible provider:

```rust
pub struct CodypendentSkillsProvider {
    registry: Arc<dyn SkillRegistry>,
    retriever: Arc<dyn SkillRetriever>,
    scope: ScopeContext,
    policy: Arc<dyn PolicyEngine>,
    loaded: Arc<LoadedSkillSet>,
}
```

`before_run`:

1. retrieves semantically relevant skills;
2. filters by scope, trust, and permissions;
3. injects a compact catalog;
4. exposes load/read tools;
5. records selected candidates.

Future script execution must go through Codypendent's sandbox and capability broker.

## Tool integration

`FunctionTool` and `ToolDefinition` become the execution-compatible representation. Codypendent maintains richer registry metadata outside the framework and creates framework definitions only for selected tools.

Middleware enforces:

- policy;
- approvals;
- timeouts;
- rate limits;
- redaction;
- tracing;
- artifact conversion.

## Context providers

Implement providers for:

- session history;
- knowledge retrieval;
- repository map;
- active IDE context;
- selected documents;
- code graph;
- GitHub context;
- compacted episode state.

Provider order matters. History and retrieval run before compaction; final policy/redaction runs immediately before the provider request.

## Workflows

Use framework workflows for in-process graph execution and orchestration patterns. Codypendent adds:

- durable node records;
- queue and scheduling;
- worktree allocation;
- task budgets;
- recovery policy;
- external event correlation;
- client projections.

A Codypendent workflow definition compiles into a framework graph plus daemon metadata.

## Checkpoints

Implement:

```rust
pub struct SqliteCheckpointStorage {
    db: SqlitePool,
    artifacts: ArtifactStore,
}
```

The checkpoint should include graph signature and artifact references. Database writes and daemon workflow state must share a transaction boundary or a recoverable outbox pattern.

## Compaction

Use framework message compaction as the final request-shaping layer.

Codypendent's event/episode compaction happens earlier and produces structured context. The two layers solve different problems:

- daemon compaction: preserve durable reasoning state over long sessions;
- framework compaction: fit the final message list into a model budget.

## Provider coverage

The framework provider crates cover a strong initial set. Codypendent's “top 50 providers” goal should be met through:

1. native framework providers for important families;
2. OpenAI-compatible configuration;
3. optional gateway compatibility;
4. external agent-runtime adapters;
5. contribution of reusable provider crates upstream.

Do not create fifty bespoke implementations before usage justifies them.

## Contribution opportunities

Features that could improve both projects:

- registry-backed skill provider;
- sandboxed skill scripts;
- SQLite history and checkpoint providers;
- structured tool provenance;
- semantic tool selector;
- durable workflow event hooks;
- ACP access to ordered raw tool updates and exact permission options;
- artifact-aware compaction;
- richer model capability metadata;
- framework-to-daemon event bridge.

## References

- Crate: https://crates.io/crates/agent-framework
- Repository: https://github.com/CodeHalwell/agent-framework-rs
- Core source: https://github.com/CodeHalwell/agent-framework-rs/tree/main/crates/agent-framework-core
