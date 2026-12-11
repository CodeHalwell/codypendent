# Codypendent Improvement Checklist

Reviewed against `794969d` and the desktop changes in this working tree on
2026-12-11. The [findings register](findings-register.md)
records the August baseline. A check here means the specific change is present
in source. The [verification record](#verification-record) lists checks run for this review.

## Desktop chat and search

- [x] Group search matches without changing their rank. When a later page
  reports a closed chat, disable Open for the whole group.
- [x] Refresh All chats when an earlier rename, pin, archive, restore or delete
  finishes after leaving and reopening the list.
- [x] Show each queue refusal, even if the previous error had the same message
  and the user dismissed it.
- [x] Show matching passages in long messages, preserving the original Unicode
  text within a 240-character limit.
- [x] Load secondary views on demand and the AG-UI client on first send. Keep
  drafts and navigation available if a module fails to load.

## Phase 1 — Correctness and data integrity

- [x] Fix Unicode edit spans. `unicode_normalized` in `crates/runtime/src/tools/edit_match.rs`
  compares normalized lines or blocks and returns the original text. Regression cases
  include multibyte prefixes and ambiguous matches.
- [x] Remove the misleading `/undo` palette entry, hint and transcript note from the TUI.
- [x] Make the cancel/pause handoff atomic. `RunControlRegistry` in
  `crates/codypendentd/src/executor.rs` keeps both pending sets under the same mutex.
  `run_control_survives_concurrent_start_stop_traffic` covers concurrent operations.

## Phase 2 — SDK, daemon and language servers

### UI SDK

- [x] Align the four first-party components with `SurfaceOptions`, caller-derived IDs
  and `Badge` messages. Browser screenshots and diff patches have size limits.
  `sdk/ui/test/first-party/catalogue.test.tsx` covers the components.
- [x] Handle abort and timeout rejections in `MediatedUiBridge.invoke`.
- [x] Guard repeated shutdown and reach the disposed state even if transport close
  rejects. See `sdk/ui/test/worker-runtime.test.ts`.
- [ ] Ensure transport cleanup also runs if a surface or error callback throws.
  `#shutdown` in `sdk/ui/src/worker/runtime.ts` still runs these before the close guard.
- [x] Bound the stdio drain wait and handle stream close and error in
  `sdk/ui/src/worker/stdio.ts`.

### Daemon

- [ ] Close the potential missed wakeup in `collect_output_until_deadline`
  (`crates/daemon/src/unified_exec/process.rs`). The buffer drain precedes
  registration for the next `notify_waiters` wakeup.
- [ ] Record the effective verdict for hook execution errors. The error branch of
  `map_outcome` in `crates/daemon/src/hook_exec.rs` still logs `deny` in warn mode.
- [x] Preserve the safety patch in the actual artifact store on fork-stash failure.
  See `a_failed_fork_stash_reapply_stores_its_safety_patch_where_readers_look`
  in `crates/codypendentd/src/executor.rs`.

### LSP client

- [x] Reject frames over 32 MiB before allocating the body in
  `crates/knowledge/src/lsp/transport.rs`.
- [x] Bound and sanitize diagnostic messages and sources using
  `sanitize_diagnostic_message` in `crates/knowledge/src/lsp/client.rs`.
- [x] Give Pyright sole ownership of `.py` and `.pyi` in the server roster.
- [x] Verify the markerless-root policy. Selected servers deliberately fall back
  to the worktree. Tests in `crates/knowledge/src/lsp/servers.rs` cover that case and
  reject files outside the worktree.

## Phase 3 — Hardening

- [ ] Prevent earlier instruction files from exhausting the 64 KiB budget before
  local files are reached (`crates/runtime/src/instructions.rs`, `respects_max_bytes`).
- [x] Validate `workflow_id` before constructing the destination path in
  `persist_user_workflow` (`crates/codypendentd/src/workflows.rs`).
- [ ] Remove the dead allowlist branch in `seatbelt_profile`. The executor already
  rejects unsupported network allowlists before launch in `crates/sandbox/src/executor.rs`.
- [x] Build ACP install and lookup paths using `safe_path_component` for both agent
  ID and version in `crates/integrations/src/acp_registry.rs`.
- [x] Use the same trimmed checksum for parsing and comparison in `crates/sandbox/src/verify.rs`.
- [x] Reject blank manifest IDs, versions and publishers in `crates/sandbox/src/manifest.rs`.
- [ ] Define handling of remaining Unicode format characters. `contains_unsafe_control`
  in `crates/council/src/service.rs` covers selected bidi controls and the BOM.
- [ ] Avoid matching quoted idempotency markers. `body_matches_key` in
  `crates/integrations/src/github/idempotency.rs` searches the entire body.
- [x] Return `None` from `UiWorker::selection()` before negotiation in
  `crates/ui-host/src/runtime.rs`.
- [x] Check migration numbering against the append-only manifests. Preserve the
  existing 0019 → 0022 gap. The immutability check rejects retroactive insertion.

## Phase 4 — Roadmap and release readiness

- [x] Update the [roadmap](../ROADMAP.md) for desktop session management, live
  diagnostics, session forking, the `wasmi` host, hooks, TUI voice capture,
  composer features and the generated protocol SDK.
- [x] Confirm council session closure uses the existing `CloseSession` command
  in `crates/council/src/service.rs`.
- [ ] Verify live graph edges, skill invocation, brokered secrets, multimedia
  clipboard and IDE capture, and the restricted setup assistant end to end.
- [ ] Verify production Cloud IAM and OAuth token providers. The delegated
  resolver in `crates/runtime/src/models.rs` requires a configured provider.
- [x] Confirm opt-in routing, persisted model profiles and measured model-profile
  canary evidence in the daemon. The core eval corpus has 13 fixtures.
- [ ] Verify live routing quality, production first-use probes, shadow/canary
  traffic assignment and expansion to the planned 50–100 eval cases.
- [ ] Verify OTLP export, browser tools and GitHub App support in production clients.
- [x] Add macOS compilation and sandbox tests in the `test-macos` CI job.
- [x] Enable weekly dependency updates in [Dependabot](../.github/dependabot.yml).
- [x] Enforce migration checksums for the root and control-plane migration sets in CI.
- [ ] Verify the upgrade path for databases affected by the historical 0003
  checksum change described in the [v0.5.1 notes](../docs/releases/v0.5.1.md).

## Verification record

- [x] Desktop typecheck, production build and 773 tests across 93 files passed
  on 2026-12-11. The two native fixture isolation and cleanup tests also passed.
- [x] All 431 daemon unit tests passed, including eight session library tests.
  The 11 tests in `session_library_it` also passed. The protocol SDK passed
  543 tests using the matching CLI for integration.
- [x] The [Linux native chat tests](../apps/desktop/README.md#native-chat-smoke-test-on-linux)
  passed with a debug Tauri window, Rust daemon and loopback model. Both the
  SDK and desktop composer started runs that completed while the window was
  closed. Reopening restored the reply. Search found a match beyond the first
  240 characters and pinning refreshed the result without another model call.
- [x] `npm run perf:startup` in `apps/desktop` measured 486,245 bytes of initial
  JavaScript, down from 786,196 before splitting the bundle. The gzip totals
  were 148,548 and 222,935 bytes respectively. These figures include the
  entry and its static imports.
- [x] UI SDK typecheck and tests passed on 2026-12-11 with `npm run typecheck`
  and `npm test -- --maxWorkers=2` in `sdk/ui` (86 tests across 14 files).
- [x] VS Code extension typecheck and tests passed on 2026-12-11 (329 tests
  across 15 files). The Vitest report and source counts matched all 14
  documentation markers.
- [x] `check_migration_immutability.py` passed for both manifests on 2026-12-11
  (55 root migrations and 11 control-plane migrations).
- [ ] Run `cargo clippy --workspace --all-targets` and the Rust regression tests for this revision.
- [ ] Verify worker cleanup on exceptional paths and review remaining wire payload limits.
- [ ] Compare remaining roadmap and README claims with packaged builds.
