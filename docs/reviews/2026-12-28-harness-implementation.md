# Codypendent harness implementation

28 December 2026 · Worktree `codex/main-review-fixes` · Base `732c300` plus local changes

This checkout supplies the desktop build. The other checkout, `codex/harmonised-coding-harness`, has a different framework version and retains its own edits. No app was installed or published.

## Changes operators will see

- After selecting a project, wait for the confirmed root. A failed switch keeps the draft. Unsaved VS Code changes must be saved before an editor action.
- The first Build starts from HEAD by default. Run `codypendent baseline working-copy` inside a checkout to include saved, non-ignored tracked and new files where repository read policy permits. Use `codypendent baseline head` to restore HEAD. A repository without a commit gets a preflight error.
- Retry keeps the requested route. Desktop also offers **Retry with selected model**. In the TUI use **Alt-R** for the original strategy or **Alt-Shift-R** for the current selection.
- A completed run may still be unverified, blocked or failed. Inspect **Final tree** and **Check details** on desktop. The original task determines which checks are required.
- Stored publication plans predating repository binding need a fresh preview and approval. Recreate a workflow after its bound checkout or policy changes. Start the updated daemon and clients together. The new schema migrations are `0059_harness_evidence.sql` and `0060_workflow_provenance.sql`.

## Audit results by finding

| ID | Implementation | Focused evidence |
|---|---|---|
| 01 | Project selection detaches the previous session, holds a pending target and guards send, queue and execution against the confirmed root. | Headless Chrome with two Git repositories and a synthetic transport, stale-session and daemon mismatch tests. |
| 02 | Publication binds repository identity and path, Git destination, base, preimage and rendered bytes. Live and recovered applications revalidate the plan. | Start in A, attach B, recover in C. Only B changes. Drift, missing checkout, rejection and old plans stop. |
| 03 | Per-checkout HEAD or working-copy preference. Snapshot via private index with a separate agent diff. | Staged, unstaged, untracked, ignored, index preservation, missing HEAD and checkout-local settings. |
| 04 | Deferred TUI sends carry the intended transition and session. Failure and supersession restore the draft. | Delayed, rejected and superseded switches. |
| 05 | Durable submission identity gives create and start distinct keys. Replays return receipts. Live effects are limited to new commands. Queue clearing shares the cancellation transaction. | Lost acknowledgement, repeated text, replayed cancellation and replayed resume after a later pause. |
| 06 | The native loop drains pending steering at safe points and at Finish. Dequeue and the text-bearing acknowledgement commit together. Unsupported routes leave a follow-up pending. | Exactly one extra recorded request at Finish, restart replay, stable queue and legacy empty markers. |
| 07 | Terminal projection, completion, sequence and outbox are reconciled. Startup repairs missing receipts and settles terminal leases. | Double recovery, paused leases and closing attached sessions after successful, failed or rejected publication. |
| 08 | Required checks are tied to the final tree. A different suite cannot erase a failure. Unavailable checks have a separate state. | Ordinary Build, Auto, Critique, ACP and workflow checks, failure then repair, mutation and missing evidence. |
| 09 | Workers export patches from a private index. Each patch must reproduce its final tree. Verification selects explicit dependency receipts and rejects ambiguous inputs or tree drift. | Mixed committed, staged, new and binary changes, consolidation, conflicts and tests that change the checkout. |
| 10 | The workflow binds its environment and rechecks repository and policy before dispatch. Agent and direct tools are restricted by effective policy. | Repository denial, global network restriction, policy drift and missing repository. |
| 11 | Editor launches distinguish path from repository ID. Frozen inputs include action, file, version, range and diagnostic as relevant. Explain and Review use read-only modes. | Extension tests and five actions over a Unix socket to a recording executor. Changed files refused. |
| 12 | Dispatch records requested and selected models, endpoint, task and settings. Attempts retain provider identity, status and usage. Run billing stays separate. | SQLite reads before completion, changed solver, partial or absent coverage, timestamp and projected settings. |
| 13 | Task rates use checked outcomes and a prior from other models on the same task class. Transport health is separate. Assisted, escalated and evaluation work is excluded from independent native credit. | Unverified, failed verification, transport failure and sparse-history tests. |
| 14 | The extended suite has 40 independently pinned tasks, external controls and evidence checks. The scripted core CI smoke run uses a separate manifest. | Reference answers, no-ops, unrelated changes, test-only changes and plausible wrong answers. All shipped suites included in corpus invariants. |
| 15 | Regression evidence binds a complete case set to candidate version, fixture, grader, run IDs, settings, dispatch and spend coverage. Deadlines include grading. Canary controls match owner, repository, task and version. | Positive 13-run fixture, single-case refusal, wrong solver, settings drift, incomplete usage, dropped events and targeted cancellation. |
| 16 | Shared request planning estimates schemas and seed context, reserves output and meters each attempt before dispatch. | Small-window recording driver and capacity refusal, including escalation. |
| 17 | Queue, reopen, drain, failed-run replay and retry retain the selected strategy independently of provider responses. | Hosted Auto, Critique, Automatic and explicit pins, including duplicate text with different routes. |
| 18 | Persisted continuation snapshots replay the tail. Context refreshes per objective and current sources. Stale or damaged snapshots trigger reconstruction. | A 100,000-event synthetic UI-to-database pivot read two new rows and matched full replay. |
| 19 | Graph pages budget entries before emission and advance by delivered rows. Oversized results keep stable identifiers. | Oversized UTF-8 entries and pagination across a truncated tail. |
| 20 | The request planner resolves supported tool count and edit protocol per attempt. Effective settings and unsupported fields are recorded. Recording keys include schema and presentation. | Driver and replay checks for tool set, protocol, schema, prompt variant and model changes. |

## Verification scope

The combined focused Rust pass used locked offline dependencies and passed 87 tests across the CLI, daemon, runtime, evaluation and assembly crates. Additional targeted tests overlap this set. Desktop, SDK, Tauri and extension checks ran separately. The synthetic continuation measurement recorded 5.47 ms for two tail rows, 69 ms through the first recording-driver request and 1.55 s for full projection in a debug build. These timings describe one local run.

No live model, paid evaluation, installed desktop or interactive VS Code run was used. The headless runner records automatic approval latency. ACP has adapter-reported tool outcomes and summaries. Receipts require a supported test runner. The request meter estimates tokens. Legacy post-run memory collection can still read full history. Ordinary ungraded answers carry no success credit. Only executable model-profile or supported router versions supply offline promotion reports. Canary attribution currently supports model profiles.

Run `python3 -B evals/quality/check_corpus.py` for the offline reference and negative controls. Use an isolated environment for untrusted evaluation code. The Python subprocess runs in a scratch directory without an OS sandbox. See [the evaluation guide](../../evals/README.md) for corpus and promotion rules.
