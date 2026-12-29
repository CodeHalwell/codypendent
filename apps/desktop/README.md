# Codypendent desktop

The graphical client for `codypendentd`: a Tauri shell around a React app.
The shell's Rust side owns the daemon socket, local configuration, repository
access and the interactive terminal. Browser previews run in a sandboxed frame. The terminal client (`codypendent`) and this app attach to
the same daemon, so a session started in one is live in the other.

## First launch

1. Apple release bundles include the matching CLI, worker launcher, Node
   runtime and Monty Python sandbox. Development builds can use an installed `codypendent` on `PATH`,
   in `~/.cargo/bin`, `~/.local/bin`, `/usr/local/bin`, or `/opt/homebrew/bin`,
   or set `CODYPENDENT_BINARY` to the build to test.
2. Open the app. It starts its local service automatically when needed and
   connects as soon as it is ready. Reopening the app reuses the running service;
   a dropped connection restarts it if necessary. Startup failures show recovery
   controls and details from `<data dir>/logs/daemon.log`. Development builds can
   select a daemon with `CODYPENDENT_BINARY=/path/to/codypendent`.
3. Installed coding agents, running Ollama/LM Studio models and existing
   provider credentials are discovered in the background. Available profiles
   are added automatically; an existing model selection stays selected. Setup
   opens only when discovery cannot find a usable configuration. **Models →
   Scan again** checks for tools installed or started since launch.

The sidebar footer shows which daemon you are attached to (`daemon 0.14.0 ·
protocol 1.4 · desktop 0.14.0`) and calls out a version mismatch, which is the
usual sign of a daemon left running across an upgrade.

## Work beside chat

The desktop opens in **Workbench**. Choose **Chat** from the layout menu
or the command palette for a wider conversation with a persistent sidebar. Both use the same chat,
model controls, approvals, repository, tools and extensions. The menu at the
top left opens the conversation history and all workspace destinations.
Cmd+K or Ctrl+K opens the command palette. Cmd+Shift+P and Ctrl+Shift+P
also work. Use the appearance control for Light, Dark or System. Both layout
and appearance are saved locally.

**Midnight** is the default icon. Open **Appearance → App icon…** or
**Mods → Appearance → App icon**, or search for **Choose app icon** in
the command palette. Pick any of the eight Terminal Cat colours or the
original Fold logo. The choice is saved on this device across layouts,
themes and restarts. **Restore Midnight** returns to the default.
On macOS the Dock follows your choice while Codypendent is open. Finder
and other desktop launchers keep Midnight.

In Workbench, the toolbar is on the left. The agent sits to the right of
the editor and can dock below it. Drag a divider or focus it and press the
arrow keys to resize the agent or terminal. Use the header buttons to hide,
restore or expand a pane. Narrow windows stack the panes automatically.
Chat keeps the right-hand toolbar and a single docked tool. Both layouts
share the Workbench palette, typography and message styling. A saved Classic
preference reopens in Chat. To keep the conversation on a second screen,
choose **Open Chat in separate window** in the Agent or Chat header.
The companion follows the active conversation and can send text to the main
draft for review. Send messages and handle approvals in the main window.
Switching layouts keeps repository shells running and stops sharing their
output. If the TUI is open, Codypendent asks before closing it.

Use **Developer tools** in the top bar or the command palette to open
tools that are hidden from the toolbar. Pin favourites in **Mods**. Drag
a toolbar icon onto another icon to reorder the tools. Drag the Agent
heading to dock it on the right or below. Choose **Open separate window**
in Browser, Project search or Changes to use a second screen. Search
results open in the main editor and browser requests return to the draft.
Use the main Changes and Project search panels to edit the checkout.

- **Files** opens a tab for each selected file in Workbench. The explorer
  shows Git status, symbols under Outline and recently opened files under
  Timeline. Select code and choose **Ask agent** to add the file name, line
  range and quoted selection to the chat draft. You can edit it before sending.
  Choose **Edit file**, then save or cancel. Edits require a complete preview
  (up to 512 KiB). A change on disk blocks a stale save. Finish editing or
  explicitly discard the draft before closing the file or changing repositories.
- **Quick Open** in Workbench (Cmd+P or Ctrl+P) finds paths by typing
  part of the file name. Try `src/main.rs:32:4` for a line and column, or
  `:32` for the current file. Enter `@` or use Cmd+Shift+O or Ctrl+Shift+O
  to search the outline. Enter `>` for commands.
- **Bookmarks** mark line numbers in the primary editor. Use the bookmark
  button or F11 to toggle one. Select it in Explorer or use Shift+F11 and
  Alt+F11 to move between marks. Bookmarks stay local to each checkout.
- **Editor actions** opens with F1 inside the editor. Enable the advanced
  editor there for multi-cursor selection, folding and bracket navigation.
  Choose **Edit file** to move, duplicate, sort or comment lines. Save as usual.
- **Project search** opens with Cmd+Shift+F or Ctrl+Shift+F. Search for
  text or a regular expression, optionally matching case. Include or exclude
  files with comma-separated globs such as `*.ts, *.tsx` or `**/tests/**`.
  Choose a match to open its line. **Show replacement** supports `$1` and
  named captures in regex mode. Preview the replacements, clear the ticks
  for files to keep, then confirm. **Undo last replacement** is available
  in the same search panel. Both operations check for intervening edits.
  The search skips ignored files, links, binary files and files over 512 KiB.
  Partial results require a narrower search before replacing.
- **Changes** separates staged, unstaged and untracked files. Review patches
  inline or side by side. Stage or unstage a file or an individual hunk
  in a modified file. **Revise hunk** prepares an editable request for the
  agent. Discarding a hunk or reverting a file requires confirmation and
  keeps staged changes. **Branches** shows a graph of up to 80 commits.
  Create a local branch from HEAD, switch in a clean checkout, or confirm
  deletion of a local branch already merged into HEAD.
- **Codypendent TUI** starts the bundled interactive CLI in the selected
  repository. Click **TUI** in the Workbench status bar, choose it from the
  toolbar or command palette in either layout, or press **Ctrl+Shift+backtick**.
  Start typing as soon as the TUI opens. Use **/** for commands, **@** for files,
  **Shift+Tab** for modes, **/model** to pick a model, **/resume** to reopen
  a session or **?** for help. **Ctrl+P** opens commands mid-draft. The TUI
  uses the desktop daemon and resumes its own last session for this checkout.
  **Chat → TUI** offers to restart the TUI on the attached
  chat. This loses unsent TUI input. Running jobs continue. **TUI → Chat** opens the TUI's actual session, even after switching inside
  the TUI. Changing desktop chats alone leaves the TUI on its own session.
  It opens in the current light or dark appearance. Use `/theme` inside a
  running TUI to switch colours. Choose **Expand panel** for extra space.
  In Workbench, **Hide TUI** keeps the client running. **End TUI** closes
  only that client. Changing layout or repository closes the TUI client.
  The agent can never control the TUI through desktop terminal sharing.
- **Terminal** opens a shell in the checkout with Ctrl+backtick. Use the
  plus to add a tab, the pencil to rename it and the split button to start
  a second shell alongside it. The down arrow hides the dock. Reopening
  Terminal after a layout or project switch reattaches the same shells and
  scrollback for that checkout. Closing the dock ends its shells. Reloading
  or quitting the app ends all shells. Output and Problems show chat activity.
  **Share with agent** lets an attached Build session read new output from
  one shell and request commands or interrupts. Confirm or decline each
  input. Switching chats, changing shell tabs or leaving the checkout revokes
  sharing. Shared commands run as you, outside the agent's worktree.
- **Debugger** opens from the command palette. Enter a repository-relative
  Python or Node.js entry file and click line numbers to set breakpoints.
  Choose **Debug** and confirm execution. Continue or step over, into or out
  of a function. Select a stack frame to inspect its local variables, open
  the matching source line or use **Ask about stack** to draft a request
  with file locations. Logs and variable values stay out of the draft.
  Set a condition next to a breakpoint to pause only when it matches.
  Add up to 20 watches to inspect on each pause. Expressions support
  primitive locals, JSON literals and a single comparison or arithmetic
  operation. Function calls and arbitrary code are unavailable.
- **Test explorer** finds common named tests without executing the project.
  Use the command palette, filter by file or name and expand a file to choose
  one test. Python supports unittest and pytest. JavaScript supports Node's
  test runner and a project-local Vitest. Use **Run file** for dynamic cases.
  Cargo runs individually named Rust tests offline and refuses ambiguous
  names. **Coverage** is optional. Vitest needs its coverage provider and
  Cargo needs cargo-llvm-cov. **Ask agent to fix** drafts a request to
  reproduce the failure using the test and file name.

  Debugging and tests execute saved project code as your user after explicit
  confirmation. Use trusted checkouts. Install the appropriate runtimes and
  project dependencies first. The app uses the bundled Node runtime when
  available and looks for Python 3 and Cargo outside the project directory.
  Use **Stop** to end a process. A repository change ends active test and
  debug processes.
- **Browser** opens local development servers and HTTPS sites. On macOS
  each preview uses a private WebKit view with its own navigation history.
  Other platforms use an embedded preview that some sites block.
  When an inspection is running, the live view shows the agent's actual page.
  On a local site, choose **Point and fix → Capture baseline**. Select a
  screenshot element or use the menu to see its selector and possible
  source locations. Describe the change and choose **Add fix to draft**.
  Review the draft before sending. In an attached chat you can include the
  chosen screenshot through a single-use reference that expires in ten
  minutes. The agent requests it through the usual browser approval.
  **Compare after next run** takes three new pictures. Choose **Capture
  after** to repeat this once the server is serving the changed files.
  The captures use separate, fresh profiles at desktop, tablet and phone
  widths. They do not carry over cookies from the preview.
- **Pinned context** attaches snapshots to messages and queued prompts.
  Choose a file, preview a folder, pin a directory listing, quote a recent
  conversation message or paste documentation under **Notes**. Folder
  previews sample up to eight small source or documentation files. Edit
  the preview and choose **Pin to chat**. Check the exact text and the
  estimated token count before sending. Pins share a 32 KiB budget and
  clear on a chat or project switch. They do not track later edits.
- **Agents** launches two to four independent Build sessions. Choose each
  model and objective, then watch progress, answer questions, decide approvals
  and stop individual jobs or the whole batch. Each job uses a separate Git
  worktree based on committed content. Open a session for the transcript.
  When patches are ready and the batch has finished, open
  **Merge manager**. Choose the patches and **Preview merge**. The preview
  starts from HEAD in a temporary checkout. For conflicts, keep the previous
  version, take the incoming version or edit the file and remove the conflict
  markers. Review the combined patch and choose **Run tests**. Tests execute
  locally in a temporary copy of the tracked files with a two-minute limit.
  Use trusted code and a test command whose dependencies are available.
  The app does not install dependencies. A passing test enables **Apply tested
  patch** for that exact revision. Confirm to apply the changes to a clean
  checkout as unstaged edits. The app leaves the Git index and history alone.
  **Test HEAD and patch** runs the same test in two separate temporary
  copies so you can spot existing failures. **Prepare repair draft** lets
  you choose which details to include before sending. Preview the repair
  and retest it before applying. Checkpoint history records up to 24
  applications or 4 MiB of metadata. Restore selected unchanged files from
  the active checkpoint. Earlier entries remain available for inspection.
- **Mods** saves accents, typography, toolbar order and panel dimensions.
  Exchange layouts using Export JSON and Apply mod. Use the Extensions section
  for panels and commands, or Manage plugins for the existing runtime plugins.
  Under **Workspaces**, start with Coding, Review, Debugging or Agents,
  or save the current layout by name. The eight Terminal Cat themes work
  in light and dark mode. They leave the chosen app icon alone.
- **Developer tools → Updates** shows the running and installed build fingerprints.
  Use **Check for updates** to read the latest release with the GitHub CLI.
  Review the release notes and confirm before installing. The app retains
  a rollback copy after a successful swap. Quit and reopen to use a changed
  installation. In-place updates require the Apple silicon app in Applications
  or the installed Linux x86_64 AppImage. A published release may predate
  features in a local build.

### Search and organise a workspace

- **Search Everywhere** opens with two taps of Shift in either layout.
  Tab or Shift+Tab moves between All, Files, Classes, Symbols, Actions and Code.
  Use the arrows and Enter to open a result. File paths accept a line
  and column. Class and symbol results use a bounded scan of common
  source declarations. The panel reports skipped files and partial indexes.
- **Code** searches by intent, symbol or a call chain such as
  `workspace_discover -> local_model`. Narrow the scope with a relative
  path. **Impact map** lets you follow callers, calls and possible tests.
  Local semantic search and disk caching are independent opt-ins. Including
  unsaved edits disables both and keeps results out of chat.
  See [the discovery guide](../../docs/cli-and-tui-user-guide.md) for limits.
- **Add folder to workspace** in Explorer links up to eight more Git
  checkouts to this project. Switch folders to edit their files. Each
  has its own tabs. Removing a link leaves the directory on disk.
  Agent runs, project tasks, dependencies, databases, Git changes and
  language servers stay attached to the primary checkout.
- **Inline Git blame** shows the author, date, summary and abbreviated
  commit for the current line of a saved file. **Local history** compares
  previous versions with the opened file. Restore into a draft, then
  review and save. History keeps the previous text of successful editor
  saves in memory, up to 24 revisions per file and 32 MiB across the
  app. It clears on quit.
- **Customise shortcuts** records extra keyboard bindings for panels,
  navigation and layout commands. Use Cmd or Ctrl, Alt or Shift and a
  letter or number. Esc cancels recording. Reset removes a binding.
- **Extension marketplace** is an offline catalogue of eight bundled
  Codypendent extensions. Inspect the panels, command templates or
  colour palettes before installing. Disable or remove them here.
  The **Installed** filter also lists your own local extensions.

### Run and inspect a project

Open these panels from **Developer tools** or Cmd+K in either layout.

- **Run and build** discovers package scripts, Make targets and build
  tasks in supported projects. Save named configurations with a program,
  arguments and relative working directory. Review the command before
  starting it. Keep secrets out of saved arguments, which live in local
  storage. Tasks time out after five minutes.
- **Dependencies** lists declared packages in JavaScript, Rust and Python
  manifests. Choose the manifest and review commands for npm, pnpm, Yarn,
  Cargo or uv. Edit requirements.txt in the editor to change individual
  requirements.
- **Docker and SSH** opens a private terminal for an SSH host or a
  container. A development container uses an existing local image with
  the checkout mounted at /workspace. Review write access and loopback
  ports before launching. **Import devcontainer.json** accepts the image
  and up to eight numeric forwardPorts from 1024 to 65535. Imports default
  to a read-only checkout and ignore lifecycle commands, features and
  environment settings. SSH sessions leave the editor on local files.
- **Debugger** accepts conditional breakpoints in the entry script and
  imported project files for Python and Node. Inspect watches on pause.
- **Database explorer** opens a read-only snapshot of a project SQLite
  database up to 64 MiB. Close writers and checkpoint active journals
  first. Browse schema definitions or preview a table. Scratch runs
  create a fresh in-memory database for each script.
- **REST client** sends HTTPS requests or local HTTP requests. Enter a
  method, URL, headers and optional body. Use Cmd+Enter or Ctrl+Enter
  to send. Inspect response headers, formatted JSON, status, duration
  and the first 1 MiB of the response. Clear all resets the request.

### Edit with language servers

The file tree, editor tabs and Git changes use local Material Icon Theme
logos in both appearances. The Workbench editor supports **Cmd+F** to
find text in the current file and **Cmd+G** to jump to a line or
`line:column`. Use Ctrl on Windows and Linux.

Choose **Editor tools → Advanced editor** for folding, bracket matching,
multiple selections and split editing. Use Cmd+D or Ctrl+D to select the
next match. The split can show a second view of the same draft or another
open tab. Enable the minimap, minimap characters, sticky scroll and Vim
keybindings separately. Sticky scroll keeps enclosing scopes visible.

**AI completion** (Option+backslash), **Inline edit** (Cmd+I) and the
diagnostic fix panel can request a suggestion from a configured local
model. Add a keyless OpenAI-compatible model with an HTTP loopback /v1
endpoint in Models, then choose the model and request a suggestion.
Tab accepts a completion and Esc dismisses it. Review edits before
applying. Choosing a diagnostic to send to the agent prepares a draft.

For an inline edit, select code and press Cmd+I or Ctrl+Shift+I. Describe
the change, review the chat draft and send it. Use **Preview inline edit**
on the response to inspect the diff, then **Apply to draft**. Saving the
file is a separate step. Cross-file language server edits show a combined
preview and require confirmation. **Undo project edit** checks for changes
on disk first.

Open a file in a trusted project and choose **LSP → Enable for workspace**
beside the editor tabs. Language servers can run project tools. Access
ends when you leave the workspace or choose **Turn off for workspace**.
The editor connects one server at a time for the active file, including
unsaved edits. Truncated previews above 512 KiB stay read-only.

| Action | Shortcut or location |
| --- | --- |
| Request suggestions while editing | Ctrl+Space, then Enter or Tab to accept and Esc to dismiss |
| Inspect a symbol | Hover or Ctrl+I |
| Go to definition | F12 or Cmd+click (Ctrl+click on Windows and Linux) |
| Find references | Shift+F12 |
| Rename symbol with preview | F2 |
| Refactor selection and review available changes | Cmd+Shift+R or Ctrl+Shift+R |
| Extract a constant from a supported JavaScript or TypeScript return value or initialiser | Refactor selection |
| Review language-server fixes for a document | Editor tools → Fix all in file |
| Quick fixes and imports | Cmd+. or Ctrl+. |
| Format document | Shift+Option+F or Shift+Alt+F |
| Navigate symbols | Outline in the explorer |
| See diagnostics | Editor gutter and Problems beside the terminal |

The app bundles Pyright for Python, TypeScript and JavaScript support,
HTML, CSS, JSON, YAML, Bash, Dockerfile, GraphQL, Tailwind CSS and ESLint.
Apple silicon releases also bundle Rust Analyzer, gopls and Marksman for
Rust, Go and Markdown. Install the Rust and Go toolchains for full project
analysis. The editor also searches the local Neovim Mason installation.
Features depend on the server and project configuration. Search the LSP
menu for other languages. Missing servers show install hints. After
installing one locally, refresh the list and select it for a matching file.

For another stdio server, open **LSP → Connect another server** to see
the user-level `language-servers.json` path. Use an absolute executable
path outside the repository and refresh the list after saving.

```json
{
  "servers": [{
    "id": "my-lsp",
    "name": "Example",
    "command": "/absolute/path/to/server",
    "args": ["--stdio"],
    "languages": { "custom": [".xyz", "Customfile"] },
    "initializationOptions": {}
  }]
}
```

For local development, run `python3 scripts/prepare-language-servers.py --dev`
from `apps/desktop` to prepare the pinned server packages. These include a
separate TypeScript 6 runtime for `tsserver.js`. The desktop build uses
TypeScript 7.

When packaging an Apple silicon app, `scripts/apple-release.py stage` adds
the servers pinned in `language-servers/native-macos-arm64.json`. To package
offline, pass `--native-servers DIR` with the same pinned executables in
`DIR/bin/` and the licence files in `DIR/licenses/<command>/`.

### Install a workbench extension

In **Mods**, use **Build extension** to compose a slash command, a panel
with a project checklist or a theme with separate light and dark accents.
Preview the result before installation. Editing a disabled extension leaves
it disabled. Check shortcut conflicts before enabling it again.

For a worked example, choose **Review desk example**, inspect its manifest, then click
**Install extension**. Try the new panel and its repository-specific checklist.
Choose its theme in Mods. Type `/review:check src` in chat and press Enter to
prepare an editable review prompt. Press Enter again to send. The command
palette lists enabled panels and slash commands. Edit JSON to change the
shortcuts, replace the extension to save, or disable or uninstall it.

**Add extension** accepts a local JSON file or pasted JSON. The example below
adds a panel, a theme with light and dark accents, and two commands.

```json
{
  "version": 1,
  "id": "qa",
  "title": "Quality checks",
  "description": "Review and verify a change",
  "theme": { "light": "#245c73", "dark": "#92d5ed" },
  "panel": {
    "title": "Checks",
    "description": "Before review",
    "checklist": ["Inspect staged hunks", "Try a failing input"]
  },
  "commands": [
    { "name": "files", "title": "Browse files", "pane": "files", "shortcut": "Ctrl+Shift+F" },
    { "name": "test", "title": "Draft test request", "prompt": "Suggest edge cases for $ARGUMENTS" }
  ]
}
```

Use `/qa:files` or `/qa:test path/to/file`. Each action opens one built-in pane
or drafts a prompt. No mod can run arbitrary JavaScript or send the draft.
IDs and command names start with a lowercase letter and can include digits and
hyphens. Shortcut keys use Ctrl+Shift and one letter or digit. Each mod can
include up to 16 commands. Duplicate shortcuts are rejected.

### Let the agent check a local site

For responsive checks, request a fresh `browser.inspect` call for each
`viewport` of `desktop` (1440 × 900), `tablet` (820 × 1180) and `phone`
(390 × 844). A saved Point and Fix reference uses the original image.
It requires the same chat and URL, `screenshot: true` and no steps or
viewport.

In Browser, open a local URL and click **Ask agent** to add it to the chat
draft. Select **Build** mode before sending. The agent can also use
`browser.inspect` from the TUI. It opens a fresh, isolated Chromium session on
the daemon machine. It does not share the contents, cookies or login of the
preview frame. Use a development server with test data.

Open Browser while the agent is working to see live screenshots, the DOM,
console messages and network activity. **Take over** pauses the agent so you
can interact directly with the page. Resume the agent when ready or stop the
inspection. Use the camera button to save a frame. An approved request with
`screenshot: true` also captures a final image for the agent. The screenshot
can include visible page data. Use a local fixture with synthetic content.

Chrome or Chromium and the bundled Node runtime are required. For a custom
Chrome location, set `CODYPENDENT_BROWSER_PATH` to the absolute executable
path for the daemon. Allow the exact host and port in the user configuration
directory's `policy.toml` (under `CODYPENDENT_CONFIG_DIR` when set). Merge
the entry into any existing network list. This permission applies to network
tools generally. Repository policy can further restrict it.

```toml
[network]
allow = ["127.0.0.1:5173"]
```

For example, ask the agent to open `http://127.0.0.1:5173`, fill the name
field with Ada, click Save and read the confirmation. Review the URL and
steps before approving. The tool accepts up to 16 ordered `fill`, `click`,
`wait`, `dom` and `text` steps using CSS selectors. It returns a bounded page
snapshot and requested text. Keep all steps on the same origin. Never put
credentials into prompts, URLs or tool arguments.

## Native workspace integration

The desktop keeps chat, search and recent sessions in the sidebar, with Councils,
Workflow, Workspace and Configuration available in collapsible groups.
Use the command palette to reach every surface. The centred conversation and
composer share Codypendent's ivory, petrol and gold palette in light and dark
appearances. Model and mode controls in the composer open the configuration
screens. Smaller windows use a dismissible sidebar drawer.

Filter **Recent chats** by title. Press Enter in the filter or choose **Search
all chats** to search messages, files and archived conversations too. Results
are grouped by chat, with matching terms highlighted in titles and excerpts.
Long messages show up to 240 characters around the match. Distant terms can
appear in separate passages joined by an ellipsis.
Expand a chat’s additional matches to see more context. Open a result and
press Esc outside text fields to return to your search. In the search field,
Esc clears the query.

The workspace toolbar's **Open in** menu detects installed editors and opens the
selected checkout in VS Code, VS Code Insiders, Cursor, Zed, Windsurf, RustRover
or Antigravity IDE. On macOS it also opens the checkout in Finder or Terminal.
No editor is launched during discovery. Each hand-off revalidates the saved
checkout; terminal paths are passed as literal arguments, never shell commands.

The native **Workspace** menu provides Open Repository (`⌘O`), Focus Composer
(`⌘L`), Command Palette (`⌘K`), Toggle Sidebar (`⌘B`) and Settings (`⌘,`).
Standard macOS Edit, Services, Window and application menus remain available.

## Models, providers and keys

Automatic discovery uses installed adapters and existing sign-ins. It does not
install an agent, open a login flow or send a generation request. Slow or failed
agent handshakes are bounded and remain retryable. Your configuration and model
choice are shared with the CLI and preserved by the same locked writer.

**Models** lists every `[[model]]` in `models.toml` with two badges: credential
presence (stored, from an environment variable, or missing) and readiness. The
readiness badge comes from the running daemon's `ProbeModel` response. Opening
the picker resolves configuration and credentials without calling provider
endpoints. **Test** explicitly asks the daemon to probe the model. An older
daemon is reported as unsupported, and an unreadable configuration is reported
as an error. **Use** pins a model for the next run; that choice and the mode
persist across launches.

**Providers** lists the built-in catalog, your `providers.toml`, cached ACP
registry entries, and locally discovered agents. **Refresh agent catalog**
fetches current official registry metadata. Select an available coding agent,
review the selected repository, then **Connect agent**. This installs its pinned
adapter if necessary, completes a handshake, and saves the default profile and
all advertised models. A failed handshake saves no profiles. The legacy community
Antigravity bridge requires explicit acceptance of its account and terms risk;
this does not apply to Google's installed official Antigravity CLI.
Model profiles can be removed under **Models**. CLI, TUI and desktop updates
share the same locked, comment-preserving model-file writer.

**API Keys** shows presence only. A key you enter goes one way, into
`auth.json` at mode `0600`; nothing in the app can read it back.

## During a run

- The composer strip always names the model and mode staged for the next run
  and, while a run is live, what it is doing: `working…`, `running shell.run…`,
  `waiting for your approval`, or `retrying (2/5) · provider is overloaded ·
  next attempt in 8s` when the provider is backing off.
- The transcript shows a pulsing working row between visible updates, policy
  denials (`Blocked by policy: …`), budget warnings, and the measured usage
  once the run ends (`1,234 in · 567 out · $0.0034`; an unmeasured dimension is
  absent, never zero). `partial` identifies measured subtotals, while older
  records show `coverage unknown`. Tiny nonzero costs retain six decimals.
- An approval card shows the complete proposed action, including command
  arguments, working directory, environment and paths when supplied, plus the
  risk assessment. Supported actions offer Approve and Reject; an action type
  this client cannot interpret explains the limitation and permits rejection
  only. A question card offers the
  agent's options (radio or check boxes), a typed answer where the prompt
  allows one, and a rejection with feedback; the answer is sent as the
  protocol's own `ResolveQuestion`.
- Decisions show sending, refusal, and accepted states. A pending or accepted
  decision disables both choices, including after leaving the view and returning.
  Acceptance waits for the daemon's resolution event before retiring the card.
  Refused answers and rejection feedback stay available for retry; keyboard focus
  returns to the sending button. Reissued questions reset their drafts even when
  the prompts are identical, and reconnect retires obsolete command feedback.
- Inbox **Review** opens the session that owns an approval or question and
  focuses the full request. Missing session information and failed attachments
  produce an actionable error. **Acknowledge** and **Dismiss** organize the inbox;
  they do not decide requests. Each entry allows one pending action, displays
  refusals locally, and ignores refresh or mutation results from older connections.
- A failed run is a red card with the cause in plain words, the sanitized
  provider response folded underneath, and the next step as a button: **Open
  API keys** for an authentication refusal, **Choose a model** when none is
  configured, **Retry** with the same objective.
- **Queue** opens or collapses the follow-up list. A growing queue or a new
  queue error brings it back. Cancellation and steering stay tied to the run
  you opened them for, even when a queued follow-up starts immediately.
- New objectives and queued follow-ups clear only after acceptance. Refusals
  and connection errors preserve the draft, including edits made while a request
  is pending or after navigating away and back. Enter used to confirm IME text
  does not send the prompt.

## Live extensions

The desktop negotiates Remote UI capabilities after confirming a session
attachment. The daemon supplies verified contribution placement, snapshots,
patches and disposal messages; the renderer sends interactions and recovery
requests back over the same session-bound connection. A missed revision keeps
the last valid document visible and requests a fresh snapshot. Reconnect and
session switching discard the previous host and renegotiate. Extension identity
comes from broker evidence, never the document's own metadata.

## Agent tools and interactive results

The native AG-UI agent adapts the existing daemon's run, text, reasoning, tool
and decision events. The composer still submits to the same daemon, and its
durable journal owns the conversation. No additional model service is needed.

In Build mode, native models receive the desktop tool definitions directly.
Installed ACP agents receive the same tools through a per-run local MCP server.
The agent can read workspace context, find chats, inspect models and knowledge,
open a page or source file, and prepare a draft. Existing coding tools remain
available. Mutations continue through the daemon's normal policy and approvals.

`generateSandboxedUi` creates an interactive answer in the conversation.
`desktop.defineTool` creates a reusable `desktop.custom.<name>` helper with an
object JSON Schema and declared desktop capabilities. New computational helpers
can use `language: "python"`: their function body receives `args`, calls
`host_call(name, args)` for declared capabilities and returns JSON. Python runs
in the bundled Monty subprocess with 32 MiB memory and a five second total limit.
Existing JavaScript async function bodies remain supported when language is
omitted or `"javascript"`. Interactive HTML results retain their browser sandbox.
Helpers have no direct filesystem, native bridge or network access. Declared host calls
are separately authorised by daemon policy. Tool results return to the same
model call and are stored as verified artifacts, so reopening a chat restores
the result. **Workspace → Agent tools** shows saved definitions, schemas,
versions and capabilities, with confirmed version-checked removal.

See [the integration and acceptance record](../../docs/reviews/2026-10-19-workspace-uplift.md)
for the broker, ACP bridge and AG-UI event contracts.

## Patches and exports

Expand a patch card and choose **Load full patch** to read its verified artifact.
The panel shows up to 1 MB of text and explains when the view is truncated.
**Save file…** opens the native save dialog and saves the complete artifact.
Analytics and session exports offer the same save action once their export
artifact is ready. Cancelling the dialog is reported as cancellation; errors
keep the action available for another attempt.

The shell streams Save downloads in bounded chunks into a private file beside
the destination. It verifies the complete length and SHA-256 and syncs the file
before replacing the destination atomically. A failed fetch or write preserves
an existing export. Save can exceed the preview reader's 64 MiB limit without
buffering the whole file. The browser cannot supply a save path; saving requires
the connected desktop shell.

A changed artifact reference or connection clears old loaded content and Save
notices. Late results cannot appear under a newer artifact, even when its ID is
unchanged. Load and Save retain keyboard focus while pending and restore their
button after completion or refusal.

## Queued follow-ups

Queue edits retain their draft after refusal and while the panel is closed or
another desktop view is open. Save, Send next, and Remove share a pending guard
for each prompt; another prompt can still be changed independently. Acceptance
closes only the draft that was submitted, so typing further changes while Save
is pending does not lose them. The displayed queue changes only when the daemon
reports its new contents.

Edit focuses the text field. `⌘Enter` / `Ctrl-Enter` saves and `Esc` cancels;
neither shortcut interrupts an IME composition. Pending actions retain focus on
their row, and refusal restores the triggering control unless focus was moved
elsewhere. Session switches discard the previous session's editor and feedback;
late replies from retired connections or attachments cannot change the new
session's queue error.

## Keyboard

`⌘K` / `Ctrl-K` opens the command palette from anywhere, `/` does the same when
you are not typing in a field, and `Esc` closes the topmost overlay or goes
back to the previous view. The palette's **Keyboard shortcuts** entry lists the
rest. Every button has a keyboard equivalent, keyboard focus is always visible,
and the app honours `prefers-reduced-motion`.

## Theme

Both layouts use the palette in `theme.css` and the component styles in
`desktop-workbench.css` and `agent-pane.css`. The editor, agent and terminal follow
the same appearance. The terminal resolves the current colours for its
canvas when appearance changes. An extension can supply separate light and
dark accents and canvas colours. See the [Review desk example](src/components/workbench/review-desk.json).

## Development

```bash
npm ci
npm run desktop:dev
```

The development command builds the linked SDKs and matching CLI/worker before
opening the hot-reload shell. The shell starts its service automatically.
Native desktop builds require Rust 1.96 or newer; shared libraries and the CLI
retain their existing requirement. Tauri dev/build hooks use Python 3 to prepare
the pinned Monty worker, verify its release checksum and bundle it automatically.
Packaged users need no separate Python, Monty or Node installation.
`npm run check`, `npm run build` and scoped `npx vitest run test/<file>` remain
available separately. Linux needs the Tauri platform dependencies.

`npm run perf:startup` builds in memory and reports the bytes in the JavaScript
entry and all its static imports, counting shared files once. Chat, All chats
and Inbox are available immediately. The AG-UI client loads on first send and
secondary views load when opened. The measurement excludes those deferred
imports, styles and native startup time.

### Native chat smoke test on Linux

With the linked SDKs built, a matching debug CLI, WebKitGTK WebDriver and a
display available, run these commands from `apps/desktop`.

```bash
npm run build:native-window-smoke
npm run test:native
npm run test:native -- --desktop-submit
```

The first test starts a run from the SDK. The second uses the desktop composer.
Each opens a real Tauri window, closes it during the run and checks replay,
search, pinning, workflow preview and memory after reopening. A local model
fixture and isolated settings keep these checks independent of credentials.
Set `CODYPENDENT_XVFB` to the Xvfb executable for a private virtual display.
Set `CODYPENDENT_TEST_BINARY` and `CODYPENDENT_DESKTOP_BINARY` if the CLI and
desktop binaries are outside their default Cargo target directories.
`CODYPENDENT_SMOKE_OUTPUT` selects a directory for screenshots and a JSON report.
Use a separate directory per run to keep both reports.

The Rust side is its own Cargo workspace (`src-tauri/`), checked, linted and
tested separately: `cargo test --manifest-path src-tauri/Cargo.toml`.
For direct Cargo builds, first run
`python3 scripts/prepare-monty-runtime.py --output ../../target/debug` from this
directory. `npm run tauri:build` prepares the release worker and Tauri sidecar;
Apple staging verifies and signs the bundled worker with the other app binaries.

### Local macOS reinstalls

For local rebuilds of a self-contained `/Applications/Codypendent.app`, keep the
same Keychain identity and bundle ID so macOS can recognise the app across
updates. The private key stays in Keychain. This workflow is separate from
the Developer ID release and notarisation pipeline.

On a Mac with an existing ad hoc installation, choose a dedicated self-signed
Code Signing identity in Keychain Access. Find its full certificate fingerprint
with `security find-identity -p codesigning`. Quit the app and TUI, check
`codypendent daemon status --json` for active work and stop the idle daemon
with `codypendent daemon stop`. From `apps/desktop`, run
`npm run install:macos -- --adopt <fingerprint>` once. Then grant Screen
Recording to the [new identity](../../docs/portable-workflows.md). The installer
stores only the public fingerprint in
`~/Library/Application Support/Codypendent Signing/identity.sha1`.

For subsequent installs, close the same processes and use one of these commands
from `apps/desktop`. Only install trusted local build outputs.

```sh
# Build the frontend and desktop, keeping the installed CLI and runtime.
npm run install:macos -- --build
# Or install already built binaries. Either flag can be used on its own.
npm run install:macos -- --desktop /path/to/codypendent-desktop --cli /path/to/codypendent
# Or replace all resources and helpers with a complete, locally staged bundle.
npm run install:macos -- --bundle /path/to/Codypendent.app
```

The installer checks the installed identity, verifies the staged runtime,
signs the outer bundle, and checks the signature and designated requirement
before and after the atomic swap. It refuses to substitute a different key.
It retains the old app under `~/Library/Application Support/Codypendent Backups`
and rolls back a failed final check. Run `npm run install:macos -- --check`
to verify the current identity without reinstalling.

## Knowledge surfaces

The **Skills**, **Memory**, **Docs** and **Plugins** views read through one
typed transport (`src/components/knowledgeTransport.ts`), which the shell
implements in two halves. The lists — registry items, memories, learnings,
documents — are the shell's own read of the daemon's SQLite database
(`src-tauri/src/knowledge.rs`), opened read-only and mapped to cards exactly
as the terminal client's harness maps them, so both clients show the same
facts; before the daemon has ever run there is no database, and the panel says
so rather than showing an empty list. The mutations — correcting or forgetting
a memory, creating, editing and publishing a document, the Remote UI plugin
lifecycle — are protocol commands on the live connection (`daemon.rs`), and a
document edit is composed as the TUI composes it: lease the block, apply the
edit, release the lease. Memory commands are scoped to the selected repository,
so they ask for one when none is selected.

Outside the shell (a browser tab, a test) there is no transport; the four
views then render an explicit unavailable panel naming the commands they need
and wear a "not in this build" badge in the sidebar and palette.

### Analytics and session recovery

Analytics can load additional pages without changing the original time window.
A failed page preserves the loaded measurements for retry; changing filters or
reconnecting retires old query/export responses. Metric cards label partial
bucket coverage, and tiny nonzero costs remain visible.

Session lifecycle actions show a pending state and reject duplicate sends.
Rename/delete dialogs retain failures for retry; rename preserves the typed
title. Keyboard focus stays inside pending dialogs and returns to the draft or
Cancel after a refusal. Deleting a row returns focus to search. A successful
mutation refreshes search results and invalidates old cursors. Renames and
deletions also update Recent chats. Deleting the attached chat keeps your
unsent draft and starts the next prompt in a new chat. Session search offers
an explicit retry after a failed request.
