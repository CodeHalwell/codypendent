# Working across Codypendent chats, terminals and devices

## Build a review in one draft

1. Select code in Workbench and choose **Attach**. Select terminal or embedded TUI output and use **Attach** there too. **Quote** adds a selected passage or the full reply. In the separate Chat window, quotes stay in that window's draft until you add it to the main draft.
2. In **Changes**, compare uncommitted work, a turn preview, changes since a branch diverged, or two commit endpoints. Select **+** on a line, add a comment, and repeat across files. The before and after line numbers stay distinct.
3. Use **Attach** above the composer for chat search, pull requests and window content. Type `@query` to find chat excerpts. Type `#` and choose **Load open pull requests** to search the first page from the project's configured Git host. Pull requests carry metadata including their head when available.
4. Open each reference to inspect the exact text, edit a comment, or remove it. The code and diff excerpts are snapshots. A file opened later may have changed. **Stash** keeps an unfinished draft and its references in this window for the current chat. Restore it before closing the app.

Pastes of at least 32 KiB become inspectable references. Messages containing references have a 256 KiB budget. Sending or queueing consumes accepted references. A refused send leaves them available.

**Page text** captures visible Codypendent labels and excerpts. With a connected chat on macOS, choose **This window** for the current Codypendent page, then **Capture in 3s**. To capture another app, choose **Active window** and switch to it during the countdown. On macOS 14 and later Codypendent uses ScreenCaptureKit for the selected window. For external capture, enable Codypendent in **System Settings → Privacy & Security → Screen & System Audio Recording**. If missing, click **+**, press **⌘⇧G** and enter `/Applications/Codypendent.app`. Reopen the app if prompted.

For local builds, use the [macOS installer](../apps/desktop/README.md#local-macos-reinstalls) to keep the same signing identity across rebuilds. When migrating from an ad hoc build, an enabled switch may still refer to the old signature. If needed, remove Codypendent from the upper list with **−** and add the installed app once with **+**. Leave **System Audio Recording Only** unchanged.

**Include controls** requests accessibility labels. Expand **Window details** to inspect the captured metadata. Review the image and labels before sending. The desktop saves the image for the current chat on submission. An agent with `browser.inspect` can retrieve it once within ten minutes. A long queue can outlive the image.

### Terminal controls

| Action | Shortcut |
| --- | --- |
| Quote the last reply | Alt-Q |
| Select a card and quote it | Alt-↑ or Alt-↓, then Alt-Q |
| Expand references into editable draft text | Alt-P |
| Swap the draft with the saved draft | Alt-S |
| Copy the focused card | Alt-Y |

**Insert in TUI** pastes the desktop's text references into the visible embedded TUI for review. It does not submit them. A shell's **History** control offers opt-in local storage of up to 600 rows or 64 KiB of recent plain text per project and shell slot. Output can include secrets. **Forget and stop saving** clears that slot. Reconnecting never executes saved text.

## Change agents and review results

Use **Session tools → Prepare handoff** to draft a continuation. Review the requests, decisions, changed paths, failed attempts and pending decisions. Stop or finish the current task, choose the next connected model and send. A handoff carries evidence. It grants no approvals and never automatically repeats an interrupted operation.

During long sessions, Codypendent reserves space for the original goal, recent work and the current request. It uses a recent context size for a matching task and model when available. Token limits and subscription allowances are independent.

**Subscriptions** shows Codex, Claude, Copilot and Antigravity launch configuration, reported limits and reset times, observed completion counts and average duration. Configuration does not establish sign-in. The panel refreshes every 30 seconds. An adapter must report a rate window for a percentage to appear. An expired or 15-minute-old window stops influencing Hosted Auto. Copilot's explicit quota failure starts a separate 15-minute cooldown.

Hosted Auto keeps the existing task tiers, subscription routing and preference for the newer Codex Sol release. It skips fresh exhausted profiles, discounts low balances and considers local completion and latency after four comparable outcomes. Local evidence is grouped by checkout, inferred language, task and model. A completed run is distinct from a passed check or a positive human rating.

## Organise work

Use the sidebar's group menu to find working, completed, snoozed or attention-needed chats. The row menu lets you name a group and snooze a chat for an hour. New activity wakes it. Archived chats are searchable through the library. Unobserved sessions stay under **Other**.

**Repository → Scratch chat** creates a fresh, persistent Git checkout under the application's data directory. Reconnect when prompted. No existing project is needed. **Session tools → Investigate an issue** prepares a diagnostic draft for review. Publication remains a separate action.

### Project actions

Save a file named `codypendent.toml` at the repository root. A Node project could use the following configuration.

```toml
[project]
name = "Example"

[agent]
routing = "auto"
mode = "build"

[worktree]
isolation = true
setup = "setup"

[actions]
setup = ["npm", "ci"]
dev = ["npm", "run", "dev"]
test = ["npm", "test"]
cleanup = ["npm", "run", "clean"]
```

In **Run**, choose **Review codypendent.toml**. Review each literal argument list before approving it in the selected checkout. Setup and cleanup are manual actions. The file cannot disable Build isolation. Applying the suggested model and mode updates local run defaults until changed.

## Pair a browser

1. Attach a chat in the desktop app, then choose **Companion → Enable pairing**. Copy the private link. Anyone with access to that link and the forwarded port can read the session, issue tasks and answer approvals.
2. For another device, use a trusted SSH client to forward a local port to the displayed loopback port on the desktop. For example, if the displayed port is 41234, run `ssh -N -L 127.0.0.1:41234:127.0.0.1:41234 user@desktop` on the other device. Leave the tunnel open. No public listener is required.
3. Open the link in a browser on that device. **Machines** opens another forwarded desktop in its own tab. Use distinct local ports for different machines. If the local port differs, change only the port in the corresponding private link.
4. Review recent messages, inspect the latest diff preview, start a task, steer, pause or resume, answer a question or approve one action. **Notify** requests browser notifications while the page is open. Browser support varies.
5. Choose **Revoke** on the desktop. **Disconnect** only closes the browser's own access. The desktop revokes pairing after one hour, a session change or a missed heartbeat. Refreshing the browser requires the private link again.

## Regression checks

Run `npm --prefix apps/desktop run perf` for streaming, duplicate replay, long-chat switching and heap growth. The desktop gate also exercises terminal redraw, history, navigation, the bounded symbol index and authenticated companion requests. The Rust tests cover prompt handoff, subscription windows, agent process cleanup, TUI draft actions, PTY lifetime and real Git comparisons in temporary checkouts.

The interaction patterns follow [T3 Code](https://github.com/pingdotgg/t3code/tree/09ca3770) and use Codypendent's existing session, worktree, approval and model services.
