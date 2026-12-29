import { MessageSquareDashed, Plus } from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import { requirePageKey } from "./components/workbench/pageKey.js";
import { SubscriptionPanel, useCompanion } from "./components/Companion.js";
import { ThreadStatus, useThreadStatus } from "./components/ThreadStatus.js";
import { ActivityPreference, SessionActions } from "./components/SessionActions.js";
import { RunPatchDialog, resolvePatchLink, type PatchLink } from "./components/RunPatchDialog.js";
import { ReviewTurns } from "./components/workbench/ReviewRange.js";
import { useContextShelf } from "./components/ContextShelf.js";
import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { QuestionOutcomeView, SessionId } from "./types.js";
import { Navigation, NAV_GROUPS, type DesktopView } from "./components/Navigation.js";
import { DesktopAgent } from "./agui/DesktopAgent.js";
import { useDesktopTools } from "./agui/useDesktopTools.js";
import type { DesktopContext } from "./agui/types.js";
import type { ArtifactRef } from "@codypendent/protocol";
import type { ApprovalGrant } from "./approval.js";
import { Transcript } from "./components/Transcript.js";
import { Composer } from "./components/Composer.js";
import { RunModelPicker } from "./components/RunModelPicker.js";
import { ApprovalModePicker } from "./components/ApprovalModePicker.js";
import { StartupModelDiscovery } from "./components/StartupModelDiscovery.js";
import { useStartupModelDiscovery } from "./useStartupModelDiscovery.js";
import { modelLabel } from "./modelPresentation.js";
import { PlanHandoff } from "./components/PlanHandoff.js";
import { completedReply } from "./planHandoff.js";
import { createWorkflowLaunchMemory } from "./components/workflowInputs.js";
import { Steering } from "./components/Steering.js";
import { PromptQueue } from "./components/PromptQueue.js";
import { usePromptQueueActions } from "./usePromptQueueActions.js";
import { ConfirmCancel, runAtStake } from "./components/ConfirmCancel.js";
import { ConnectionBanner } from "./components/ConnectionBanner.js";
import { ViewBar, viewLabel } from "./components/ViewBar.js";
import { isTerminalShared, requestTerminal } from "./components/workbench/sharedTerminal.js";
import { extensionCommands, expandCommand, useExtensions } from "./components/workbench/extensionLibrary.js";
import { StudioSettings } from "./components/workbench/StudioSettings.js";
import { Everywhere } from "./components/workbench/Everywhere.js";
import { openFile } from "./components/workbench/openFile.js";
import { useStudioKeys } from "./components/workbench/keyBindings.js";
import { canCloseWorkbench } from "./components/workbench/editorGuard.js";
import { ContextView, latestContextUsage } from "./components/ContextView.js";
import { useChatWindow } from "./components/workbench/ChatWindow.js";
import { usePanelActions } from "./components/workbench/PanelWindows.js";
import { estimate, PinnedContext, usePins } from "./components/workbench/PinnedContext.js";
import { Workbench, paneCommands, panes } from "./components/workbench/Workbench.js";
import { useDesktopLayout, type Layout } from "./components/workbench/useDesktopLayout.js";
import { AppIconProvider } from "./components/AppIcon.js";
import { WorkspaceBar } from "./components/WorkspaceBar.js";
import { preferredWorkspaceEditor } from "./components/WorkspaceLauncher.js";
import { useNativeDesktopActions } from "./useNativeDesktopActions.js";
import { useWorkspacePreferences } from "./useWorkspacePreferences.js";
import { SessionLibrary } from "./components/SessionLibrary.js";
import { InboxView } from "./components/InboxView.js";
import { CommandPalette, type PaletteEntry } from "./components/CommandPalette.js";
import { ShortcutsCard } from "./components/ShortcutsCard.js";
import type { ProviderRow, RunDefaults } from "./components/localConfig.js";
import {
  Onboarding,
  onboardingSkipped,
  readOnboardingStatus,
  setOnboardingSkipped,
  shouldOpenOnboarding,
} from "./components/Onboarding.js";
import { localConfigClient, shellAvailable } from "./components/localConfig";
import type { RepositorySelection } from "./localConfig.js";
import {
  missingBridge,
  unloaded,
  type DocCard,
  type KnowledgeTransport,
  type LearningCard,
  type LearningMutation,
  type Loaded,
  type MemoryCard,
  type SkillCard,
  type UiPluginLifecycleStatus,
} from "./components/knowledgeTransport.js";
import { useDaemon } from "./useDaemon.js";
import { useConnectionPresentation } from "./useConnectionPresentation.js";
import { useModelRecovery } from "./useModelRecovery.js";
import { newCouncilDraft, useCouncilRun } from "./useCouncilRun.js";
import { runLifecycleAffordance } from "./daemonState.js";
import { createKnowledgeTransport, type DesktopTransport } from "./transport.js";
import type { NotificationSink } from "./osNotifications.js";
import { useCommandActions } from "./useCommandActions.js";
import type { InboxDeepLink, InboxEntry, PublishTarget } from "@codypendent/protocol";

/** Load secondary tools only when their workspace is opened. */
const AgentToolsView = React.lazy(() => import("./agui/AgentToolsView.js").then((module) => ({ default: module.AgentToolsView })));
const SkillsView = React.lazy(() => import("./components/SkillsView.js").then((module) => ({ default: module.SkillsView })));
const MemoryView = React.lazy(() => import("./components/MemoryView.js").then((module) => ({ default: module.MemoryView })));
const PluginsView = React.lazy(() => import("./components/PluginsView.js").then((module) => ({ default: module.PluginsView })));

const BacktrackView = React.lazy(() => import("./components/BacktrackView.js").then((module) => ({ default: module.BacktrackView })));
const RepoPicker = React.lazy(() => import("./components/RepoPicker.js").then((module) => ({ default: module.RepoPicker })));
const CouncilBrowser = React.lazy(() => import("./components/CouncilBrowser.js").then((module) => ({ default: module.CouncilBrowser })));
const ModelPicker = React.lazy(() => import("./components/ModelPicker.js").then((module) => ({ default: module.ModelPicker })));
const ProviderPicker = React.lazy(() => import("./components/ProviderPicker.js").then((module) => ({ default: module.ProviderPicker })));
const ApiKeys = React.lazy(() => import("./components/ApiKeys.js").then((module) => ({ default: module.ApiKeys })));
const ModePicker = React.lazy(() => import("./components/ModePicker.js").then((module) => ({ default: module.ModePicker })));
const AnalyticsDashboard = React.lazy(() => import("./components/AnalyticsDashboard.js").then((module) => ({ default: module.AnalyticsDashboard })));
const DocsView = React.lazy(() => import("./components/DocsView.js").then((module) => ({ default: module.DocsView })));
const EdgesView = React.lazy(() => import("./components/EdgesView.js").then((module) => ({ default: module.EdgesView })));
const WorkflowView = React.lazy(() => import("./components/WorkflowView.js").then((module) => ({ default: module.WorkflowView })));
const KanbanView = React.lazy(() => import("./components/KanbanView.js").then((module) => ({ default: module.KanbanView })));
const BlackboardView = React.lazy(() => import("./components/BlackboardView.js").then((module) => ({ default: module.BlackboardView })));
const CouncilBuilder = React.lazy(() => import("./components/CouncilBuilder.js").then((module) => ({ default: module.CouncilBuilder })));
const CouncilResults = React.lazy(() => import("./components/CouncilResults.js").then((module) => ({ default: module.CouncilResults })));

/** The bridge commands each surface needs, named in its unavailable panel. */
const REQUIRED_COMMANDS = {
  skills: ["list_skills"],
  memories: ["list_memories", "correct_memory", "forget_memory"],
  learnings: ["list_learnings", "mutate_learning"],
  docs: [
    "list_documents",
    "create_document",
    "acquire_document_lease",
    "mutate_document",
    "release_document_lease",
    "publish_document",
  ],
  plugins: [
    "list_ui_plugins",
    "smoke_test_ui_plugin",
    "enable_ui_plugin",
    "approve_ui_plugin_update",
    "reject_ui_plugin_update",
    "revoke_ui_plugin",
  ],
} as const;

/** Load extension rendering only after a confirmed session attachment. */
const RemoteUiHost = React.lazy(() => import("./components/RemoteUiHost.js")
  .then((module) => ({ default: module.RemoteUiHost })));

// Suspense covers pending imports. Isolate a failed one so the sidebar and
// unsent draft stay usable, and reset the failure on the next navigation.
class ViewBoundary extends React.Component<{ children: React.ReactNode; label: string }> {
  state = { failed: false };
  static getDerivedStateFromError() { return { failed: true }; }
  render() {
    return this.state.failed
      ? <div role="alert" style={{ padding: 16 }}>Could not load {this.props.label}. Try reopening Codypendent.</div>
      : this.props.children;
  }
}

/**
 * The views that read through the knowledge transport. Without one they are
 * honest dead ends, and the sidebar and palette say so up front.
 */
const KNOWLEDGE_VIEWS: ReadonlySet<DesktopView> = new Set<DesktopView>([
  "skills",
  "memory",
  "docs",
  "plugins",
]);

interface AppProps {
  /**
   * How to reach `codypendentd`. Defaults to the Tauri shell bridge, which
   * yields `null` outside the shell — the app then shows a disconnected state
   * with the reason. Tests inject a stub to drive a connected client.
   */
  makeTransport?: () => DesktopTransport | null;
  initialView?: DesktopView;
  /**
   * Where OS notifications for blocking work go. Omitted in the app, which
   * sends them through Tauri's notification plugin; a test injects a sink to
   * assert what the user would actually have been shown.
   */
  notify?: NotificationSink;
  /**
   * The knowledge surfaces' call surface (Skills, Memory, Docs, UI plugins).
   *
   * Defaults to the shell's transport (`createKnowledgeTransport`), which is
   * `null` outside the shell — a browser tab, a test. Each surface then
   * renders an explicit unavailable panel naming the commands it is waiting
   * for, never an empty list, which would assert there is nothing to show.
   * Tests inject a stub to drive the views with data.
   */
  knowledge?: KnowledgeTransport;
  /** How to reach the shell's knowledge commands; overridden only in tests. */
  makeKnowledge?: () => KnowledgeTransport | null;
}

/** Native menu shortcuts must not move focus behind a confirmation dialog. */
function blockingModalOpen(): boolean {
  return Array.from(document.querySelectorAll('[aria-modal="true"]')).some((modal) => {
    const label = modal.getAttribute("aria-label");
    return label !== "Command palette" && label !== "Keyboard shortcuts" && label !== "Workspace sidebar";
  });
}

function describe(error: unknown): string {
  if (typeof error === "string") {
    return error;
  }
  if (error instanceof Error) {
    return error.message;
  }
  return String(error);
}

/** Read a surface, or record exactly why it could not be read. */
export async function read<T>(
  fetcher: (() => Promise<T[]>) | undefined,
  commands: readonly string[],
  set: React.Dispatch<React.SetStateAction<Loaded<T>>>,
  /**
   * Whether this read's answer is still wanted by the time it arrives.
   *
   * Dropping a repository-scoped surface on a reconnect is not enough on its
   * own: a query started under the old connection is still in flight, and if
   * it settles AFTER the new one it writes the previous checkout's records
   * back over them. The screen then shows one repository's documents while
   * every mutation addresses another, and a block delete addresses a document
   * by id alone.
   */
  stillWanted: () => boolean = () => true,
): Promise<void> {
  if (!fetcher) {
    set({ items: [], status: "unavailable", detail: missingBridge(commands) });
    return;
  }
  set({ items: [], status: "loading", detail: null });
  try {
    const items = await fetcher();
    if (!stillWanted()) {
      return;
    }
    set({ items, status: "loaded", detail: null });
  } catch (error) {
    if (!stillWanted()) {
      return;
    }
    // A failed read is not an empty read. The surface says so.
    set({ items: [], status: "unavailable", detail: describe(error) });
  }
}

export const App: React.FC<AppProps> = ({
  makeTransport,
  initialView = "sessions",
  notify,
  knowledge: injectedKnowledge,
  makeKnowledge = createKnowledgeTransport,
}) => {
  // Resolved once: the shell is either there or not for the life of the app,
  // and a transport re-created per render would re-read every surface.
  const [knowledge] = useState<KnowledgeTransport | undefined>(
    () => injectedKnowledge ?? makeKnowledge() ?? undefined,
  );
  const [currentView, setCurrentView] = useState<DesktopView>(initialView);
  // Reopening the current page or chat should reveal it behind a maximised tool.
  const [viewRequest, requestView] = useState(0);
  const [libraryQuery, setLibraryQuery] = useState("");
  const [libraryFocusRequest, setLibraryFocusRequest] = useState(0);
  const viewIdentity = useRef({ view: currentView });
  if (viewIdentity.current.view !== currentView) viewIdentity.current = { view: currentView };
  const [settingsOpen, showSettings] = useState(false);
  const [everywhere, searchEverywhere] = useState<"all" | "code">();
  const [fileQuery, setFileQuery] = useState<string | null>(null);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [repository, setRepository] = useState<RepositorySelection | null | undefined>(undefined);
  const desktop = useDesktopLayout(repository && repository.path);
  const { ide, pane, setPane, revealAgent } = desktop;
  useEffect(() => { if (currentView !== "sessions") desktop.setZen(false); }, [currentView, desktop.setZen]);
  const library = useExtensions();
  const [iconPickerOpen, setIconPickerOpen] = useState(false);
  const [shortcutsOpen, setShortcutsOpen] = useState(false);
  const sidebarToggleRef = useRef<HTMLButtonElement>(null);
  const [composerFocusRequested, setComposerFocusRequested] = useState(false);
  const preferences = useWorkspacePreferences();
  const { appearance, setAppearance } = preferences;
  const compact = ide || preferences.compact;
  const sidebarVisible = ide ? desktop.navigation : preferences.sidebarVisible;
  const toggleSidebar = ide ? desktop.toggleNavigation : preferences.toggleSidebar;
  const closeSidebar = ide ? desktop.closeNavigation : preferences.closeSidebar;
  /**
   * Whether the operator has picked a view themselves yet.
   *
   * The first-run gate below runs once, asynchronously, and must never yank
   * somebody off a view they deliberately opened while it was reading.
   */
  const chosenView = useRef(false);
  /**
   * Where Escape goes back to.
   *
   * The TUI has one working surface and summons everything else over it, so
   * there is always a way out. The desktop had 22 sidebar destinations and no
   * way back at all — every secondary view was a dead end you had to leave by
   * aiming at the sidebar again. This is that way out.
   */
  const viewHistory = useRef<DesktopView[]>([]);
  /** A provider chosen on the Providers page, handed to the add-model flow. */
  const [pendingProvider, setPendingProvider] = useState<ProviderRow | null>(null);
  const selectView = useCallback(
    (view: DesktopView) => {
      if (compact) closeSidebar();
      requestView(value => value + 1);
      chosenView.current = true;
      setFocusDecision(null);
      // The history push happens here, not inside the `setCurrentView`
      // updater: StrictMode double-invokes updaters, which would push twice.
      if (currentView !== view) {
        viewHistory.current.push(currentView);
        // A wandering session should not grow an unbounded stack.
        if (viewHistory.current.length > 32) {
          viewHistory.current.shift();
        }
      }
      // A provider chosen on the Providers page opens the add-model form on
      // the NEXT visit to Models. Leaving for anywhere else abandons that
      // choice, or the form re-opened on a provider the operator had moved on
      // from every time they came back.
      if (view !== "models") {
        setPendingProvider(null);
      }
      setCurrentView(view);
    },
    [currentView, compact, closeSidebar],
  );
  const openPane = useCallback((next: Parameters<typeof setPane>[0]) => {
    if (next === "tui" && !repository) {
      selectView("repository");
      return false;
    }
    if (ide && next !== null && currentView !== "sessions") selectView("sessions");
    return setPane(next);
  }, [ide, currentView, selectView, setPane, repository]);
  useEffect(() => {
    const showEditor = () => { if (ide) selectView("sessions"); };
    window.addEventListener("cody-editor-blocked", showEditor);
    return () => window.removeEventListener("cody-editor-blocked", showEditor);
  }, [ide, selectView]);
  const searchAllChats = useCallback((query: string) => {
    setLibraryQuery(query);
    setLibraryFocusRequest((request) => request + 1);
    selectView("library");
  }, [selectView]);
  /** Escape: pop back, or fall back to the session — never a dead end. */
  const goBack = useCallback(() => {
    chosenView.current = true;
    setFocusDecision(null);
    // The history pop likewise stays out of the updater (double-invoke would
    // pop twice).
    const target = viewHistory.current.pop();
    if (target !== undefined && target !== currentView) {
      setCurrentView(target);
      return;
    }
    setCurrentView(currentView === "sessions" ? currentView : "sessions");
  }, [currentView]);
  /** The "stop opening setup automatically" preference (see `Onboarding.tsx`). */
  const [skipOnboarding, setSkipOnboarding] = useState(onboardingSkipped);
  /** The composer draft, lifted so a view round-trip cannot lose it. */
  const [composerDraft, setComposerDraft] = useState("");
  const draftRevision = useRef(0);
  const modelRevision = useRef(0);
  const liveDraft = useRef(composerDraft);
  liveDraft.current = composerDraft;
  const changeComposerDraft = useCallback((text: string) => { draftRevision.current++; liveDraft.current = text; setComposerDraft(text); }, []);
  const acceptComposerDraft = useCallback((submittedDraft: string) => {
    if (liveDraft.current === submittedDraft) { liveDraft.current = ""; setComposerDraft(""); }
  }, []);
  const [pendingProject, setPendingProject] = useState<RepositorySelection | null | undefined>(undefined);
  const projectChange = useRef(false);
  const [openingProject, setOpeningProject] = useState(false);
  const {
    state,
    reconnect,
    startDaemon,
    dismissError,
    submit,
    newSession,
    cancel: cancelNative,
    steer,
    pauseRun: pauseNativeRun,
    resumeRun,
    queuePrompt,
    updateQueuedPrompt,
    promoteQueuedPrompt,
    deleteQueuedPrompt,
    selectSession,
    mutateSession,
    resolveApproval,
    resolveQuestion,
    loadInbox,
    acknowledgeInbox,
    dismissInbox,
    queryAnalytics,
    exportAnalytics,
    transport,
  } = useDaemon(makeTransport, notify, { draft: composerDraft, accepted: acceptComposerDraft });
  const [workspaceStarting, setWorkspaceStarting] = useState(false);
  const connectionPresentation = useConnectionPresentation(state.status, workspaceStarting);
  const startWorkspace = useCallback(async () => {
    setWorkspaceStarting(true);
    try { return await startDaemon(); }
    finally { setWorkspaceStarting(false); }
  }, [startDaemon]);
  // A new connection can point to a different workspace.
  useEffect(() => {
    setLibraryQuery("");
    setLibraryFocusRequest(0);
  }, [state.connectionEpoch]);
  const commandActions = useCommandActions(`${state.connectionEpoch}:${state.status}`);
  const [focusDecision, setFocusDecision] = useState<string | null>(null);
  const [followLatestRequest, setFollowLatestRequest] = useState(0);
  const readArtifact = useCallback((artifact: ArtifactRef) => {
    if (!transport?.readArtifact) return Promise.reject(new Error("Artifact reading is unavailable on this connection."));
    return transport.readArtifact(artifact);
  }, [transport]);
  const saveArtifact = useCallback((artifact: ArtifactRef) => {
    if (!transport?.saveArtifact) return Promise.reject(new Error("Saving requires the desktop shell."));
    return transport.saveArtifact(artifact);
  }, [transport]);
  /**
   * A referentially STABLE launch-status probe.
   *
   * `ConnectionBanner` keys an effect on this, so binding it inline during
   * render handed the banner a new identity on EVERY parent render —
   * navigation, a palette toggle, a reconnect tick — and each one re-ran the
   * effect and fired another probe while disconnected. Against a silent socket
   * each call stays pending for the whole ping budget, so the probes overlap
   * and pile up. Bound once per transport instead.
   */
  const launchStatus = useMemo(
    () => transport?.daemonLaunchStatus?.bind(transport),
    [transport],
  );
  /**
   * The run whose blackboard the Blackboard panel opens on. Set by the Workflow
   * panel so "show this run's board" is one click rather than a copied id; the
   * panel still reads the board itself, so nothing is displayed that a real
   * `ReadBlackboard` did not return.
   */
  const [blackboardRunId, setBlackboardRunId] = useState<string | undefined>(undefined);
  // A dismissal lasts until the queue grows, a new command fails or we
  // switch sessions. An explicitly opened queue stays open even when empty.
  const [queuePanel, setQueuePanel] = useState<"auto" | "open" | "dismissed">("auto");
  const previousQueueLength = useRef(0);
  useEffect(() => {
    if (state.pendingPrompts.length > previousQueueLength.current) {
      setQueuePanel((panel) => panel === "dismissed" ? "auto" : panel);
    }
    previousQueueLength.current = state.pendingPrompts.length;
  }, [state.pendingPrompts.length]);
  useEffect(() => {
    if (state.promptQueueError !== null) {
      setQueuePanel((panel) => panel === "dismissed" ? "auto" : panel);
    }
  }, [state.promptQueueError, state.promptQueueFailureCount]);
  useEffect(() => { setQueuePanel("auto"); }, [state.activeSessionId]);

  /**
   * The selected repository, and the configured council names.
   *
   * The native connection confirms the active checkout. `repository` starts as
   * `undefined` meaning "not asked yet" — distinct from `null`, which is the
   * real answer "no repository is selected"; the Council run panel says which.
   */
  const repositoryRef = useRef(repository);
  repositoryRef.current = repository;
  const acceptRepository = useCallback((selection: RepositorySelection | null) => {
    if (repositoryRef.current?.path !== selection?.path && !canCloseWorkbench()) {
      throw new Error("Finish editing the open file before switching repositories.");
    }
    setRepository(selection);
  }, []);
  const [councilNames, setCouncilNames] = useState<string[] | undefined>(undefined);
  const [councilDraft, setCouncilDraft] = useState(newCouncilDraft);
  const councilRun = useCouncilRun(transport?.runCouncil && ((name, objective, onProgress) =>
    transport.runCouncil!(name, objective, { repository: repository?.path ?? null, sessionId: state.activeSessionId }, onProgress)));
  /** True while the council builder is open in place of the browser. */
  const [buildingCouncil, setBuildingCouncil] = useState(false);
  /**
   * Configured model ids for the council builder's suggestion datalists. Read
   * lazily when the builder opens — the builder declared the prop from day
   * one and was never passed it, so the operator typed model ids from memory
   * against a store that hard-refuses unknown ones.
   */
  const [configuredModelIds, setConfiguredModelIds] = useState<string[] | undefined>(undefined);
  /**
   * The staged run defaults, for the composer's status strip. The strip used
   * to hardcode "Build Mode" whatever the Mode/Model pickers had staged;
   * re-read whenever the operator lands back on the session view, which is
   * where the label shows (and the pickers are other views, so a change
   * there is always followed by a return here).
   */
  const [runDefaultsLabel, setRunDefaultsLabel] = useState<string | null>(null);
  const modelDiscovery = useStartupModelDiscovery(state.status === "connected" && shellAvailable(), localConfigClient, state.connectionEpoch);
  const modelDiscoveryReady = !shellAvailable() || modelDiscovery.settled;
  const selectedModel = useRef<string | null>(null);
  const defaultsReadGeneration = useRef(0);
  const [objectivePending, setObjectivePending] = useState(false);
  const pendingObjectives = useRef(0);
  const preparingPlan = useRef(false);
  const [planPreparing, setPlanPreparing] = useState(false);
  const [preparedPlan, setPreparedPlan] = useState<string | null>(null);
  const [workflowLaunchMemory] = useState(createWorkflowLaunchMemory);
  const [planPreparationError, setPlanPreparationError] = useState<string | null>(null);
  const refreshRunDefaults = useCallback(async (stillWanted: () => boolean, onRead?: (defaults: RunDefaults) => void) => {
    const generation = ++defaultsReadGeneration.current;
    const defaults = await localConfigClient.runDefaults();
    if (generation !== defaultsReadGeneration.current || !stillWanted()) return;
    const mode = defaults.mode.type === "Unknown" ? "Build" : defaults.mode.type;
    selectedModel.current = defaults.model;
    modelDiscovery.notifySelection();
    setRunDefaultsLabel(`${mode} mode · ${defaults.model ?? "model: daemon chooses"}`);
    onRead?.(defaults);
  }, [modelDiscovery.notifySelection]);
  useEffect(() => {
    if (currentView !== "sessions" || !shellAvailable()) {
      return;
    }
    let cancelled = false;
    void refreshRunDefaults(() => !cancelled)
      .catch(() => {
        // The fallback constant stays; a failed read must not invent a label.
      });
    return () => {
      cancelled = true;
    };
  }, [currentView, modelDiscoveryReady, modelDiscovery.catalogRevision, refreshRunDefaults]);
  useEffect(() => {
    if (currentView !== "council" || !buildingCouncil || !shellAvailable()) {
      return;
    }
    let cancelled = false;
    void localConfigClient
      .listModels()
      .then((view) => {
        if (!cancelled) {
          setConfiguredModelIds(view.models.map((model) => model.id));
        }
      })
      .catch(() => {
        // Unknown stays unknown: the field remains free text and the crate's
        // refusal stays the authority.
      });
    return () => {
      cancelled = true;
    };
  }, [currentView, buildingCouncil, modelDiscoveryReady, modelDiscovery.catalogRevision]);

  const [skills, setSkills] = useState<Loaded<SkillCard>>(unloaded);
  const [memories, setMemories] = useState<Loaded<MemoryCard>>(unloaded);
  const [learnings, setLearnings] = useState<Loaded<LearningCard>>(unloaded);
  const [docs, setDocs] = useState<Loaded<DocCard>>(unloaded);
  const [plugins, setPlugins] = useState<Loaded<UiPluginLifecycleStatus>>(unloaded);
  const [memoryNotice, setMemoryNotice] = useState<string | null>(null);
  const [docsNotice, setDocsNotice] = useState<string | null>(null);
  const [pluginNotice, setPluginNotice] = useState<string | null>(null);

  const connected = state.status === "connected";
  const projectReady = !openingProject && pendingProject === undefined &&
    (state.info?.repository === undefined || (state.info.repository !== null && state.info.repository === repository?.path));
  useEffect(() => {
    const bound = state.info?.repository;
    if (!connected || bound === undefined) return;
    if (pendingProject !== undefined && (pendingProject?.path ?? null) !== bound) return;
    setRepository(current => bound === null ? null : current?.path === bound ? current
      : pendingProject?.path === bound ? pendingProject : { path: bound, name: bound.split(/[\\/]/).pop() ?? bound });
    setPendingProject(undefined);
  }, [connected, state.info, pendingProject]);
  const [patchLink, setPatchLink] = useState<PatchLink>();
  const transcriptRef = useRef(state.transcript);
  transcriptRef.current = state.transcript;
  useEffect(() => { setPatchLink(undefined); }, [state.activeSessionId, repository?.path, state.connectionEpoch]);
  const openSourceFile = useCallback(async (file: string, line?: number, runId?: string | null) => {
    if (!transport?.openWorkspace || !transport.workspaceTargets || !repository?.path) {
      throw new Error("Choose a repository in the desktop app before opening a source file.");
    }
    if (runId && file.startsWith("/")) {
      const link = resolvePatchLink(transcriptRef.current, repository.path, runId, file, line);
      if (link) { setPatchLink(link); return; }
    }
    const editors = (await transport.workspaceTargets()).filter((target) => target.kind === "editor");
    const preferred = preferredWorkspaceEditor();
    const editor = editors.find((target) => target.id === preferred) ?? editors[0];
    if (!editor) throw new Error("Install a supported editor to open source files.");
    await transport.openWorkspace({
      target: editor.id, expectedRepository: repository.path,
      expectedSession: runId === null ? null : state.activeSessionId, expectedRun: runId === undefined ? state.activeRunId : runId, file, line,
    });
  }, [transport, repository?.path, state.activeSessionId, state.activeRunId]);
  /**
   * Whether a run-scoped command (`CancelRun`, `QueueSteering`) can actually
   * be sent: connected, and holding the run id the daemon named. Without both
   * the buttons are not offered — an affordance that cannot reach a run is
   * worse than no affordance.
   */
  const canControlRun =
    connected &&
    state.attachingSessionId === null &&
    state.sessionAttachmentConfirmed &&
    state.activeRunId !== null;
  // A completion and the next RunStarted can arrive in one render, without
  // canControlRun ever becoming false. Bind both controls to the run that
  // opened them so a confirmation or draft cannot move to its successor.
  const runTarget = useMemo(
    () => canControlRun ? { epoch: state.connectionEpoch, session: state.activeSessionId, run: state.activeRunId } : null,
    [canControlRun, state.connectionEpoch, state.activeSessionId, state.activeRunId],
  );
  const [steeringTarget, setSteeringTarget] = useState<typeof runTarget>(null);
  const [cancelTarget, setCancelTarget] = useState<typeof runTarget>(null);
  const steeringOpen = runTarget !== null && steeringTarget === runTarget;
  const cancelPending = runTarget !== null && cancelTarget === runTarget;
  /** Read cancellation details only while the confirmation is open. */
  const atStake = useMemo(
    () => cancelPending ? runAtStake(state.durableEvents, state.activeRunId) : null,
    [cancelPending, state.durableEvents, state.activeRunId],
  );
  /**
   * Which of pause/resume the daemon would accept for this run right now, or
   * `null` for neither. Read from the run state the store folded off
   * `RunStateChanged`, never from `isRunning` — see `runLifecycleAffordance`.
   */
  const lifecycle = runLifecycleAffordance(state);
  /**
   * Whether a real `QueuePrompt` can be sent: connected, with a session the
   * shell is attached to, and a bridge that offers the command. A run id is
   * NOT required — the queue is session-scoped, and queueing work for a session
   * whose run has just ended is exactly the point.
   */
  const canQueuePrompts =
    connected && projectReady &&
    state.attachingSessionId === null &&
    state.sessionAttachmentConfirmed &&
    state.activeSessionId !== null &&
    Boolean(transport?.queuePrompt);
  const promptQueueActions = usePromptQueueActions({
    scope: JSON.stringify([state.connectionEpoch, state.status, state.activeSessionId, state.attachingSessionId]),
    sessionId: state.activeSessionId,
    prompts: state.pendingPrompts,
    canMutate: canQueuePrompts,
    onEdit: updateQueuedPrompt,
    onPromote: promoteQueuedPrompt,
    onDelete: deleteQueuedPrompt,
  });
  const queueVisible = queuePanel === "open" ||
    (queuePanel === "auto" && (state.pendingPrompts.length > 0 || state.promptQueueError !== null));

  // Stable so the memoized `Navigation` — 6 groups and 22 destinations — is
  // skipped entirely while a reply streams, instead of reconciling per token.
  const openPalette = useCallback(() => {
    if (compact) closeSidebar();
    // The palette always opens on top: closing shortcuts here keeps
    // `shortcutsOpen` from going stale-true underneath it, which was letting
    // one Escape dismiss both overlays instead of just the topmost one.
    setShortcutsOpen(false);
    setPaletteOpen(true);
  }, [compact, closeSidebar]);
  const findFile = useCallback((query: string) => {
    if (!repository || !ide) return openPalette();
    setPaletteOpen(false);
    setShortcutsOpen(false);
    if (openPane("files")) setFileQuery(query);
  }, [repository, ide, openPane, openPalette]);
  useEffect(() => { setFileQuery(null); }, [ide, repository?.path]);
  const selectSessionFromNav = useCallback(
    (id: SessionId) => {
      modelRecovery.cancel();
      setFocusDecision(null);
      setCurrentView("sessions");
      requestView(value => value + 1);
      revealAgent();
      void selectSession(id);
    },
    [selectSession, revealAgent],
  );
  const startNewChat = useCallback(() => {
    // The first send may still be loading the agent or checking the model
    // before useDaemon sees the launch, even with no attached session yet.
    if (pendingObjectives.current) return;
    modelRecovery.cancel();
    if (!newSession()) return;
    setPaletteOpen(false);
    setShortcutsOpen(false);
    setFocusDecision(null);
    setQueuePanel("auto");
    setSteeringTarget(null);
    selectView("sessions");
    setComposerFocusRequested(true);
  }, [newSession, selectView]);

  // Referentially stable across renders. Inline arrows here would hand
  // `TranscriptRow` a new `onApprove`/`onReject` on every token and defeat its
  // memo entirely — the whole transcript would reconcile per token again.
  const approve = useCallback(
    (approvalId: string, scope: ApprovalGrant = "Once") => resolveApproval(approvalId, "approve", scope),
    [resolveApproval],
  );
  const answerQuestion = useCallback(
    (questionId: string, outcome: QuestionOutcomeView) =>
      resolveQuestion(questionId, outcome),
    [resolveQuestion],
  );
  // An accepted local message explicitly returns to the latest turn. Incoming
  // output alone still leaves a reader in the history they chose to inspect.
  const submitTarget = useMemo(() => ({ sessionId: state.activeSessionId, submit }),
    [state.activeSessionId, state.connectionEpoch, submit]);
  const currentTarget = useRef(submitTarget);
  currentTarget.current = submitTarget;
  const [agentError, setAgentError] = useState<string | null>(null);
  const [agent] = useState(() => new DesktopAgent({ submit: async (text) => {
    if (preparingPlan.current) return false;
    const target = currentTarget.current;
    const finishedWaiting = () => currentTarget.current !== target || selectedModel.current !== null;
    pendingObjectives.current++;
    setObjectivePending(true);
    try {
      if (shellAvailable() && !await modelDiscovery.waitForModel(finishedWaiting)) return false;
      if (currentTarget.current !== target) return false;
      return await target.submit(text);
    } finally {
      pendingObjectives.current--;
      if (!pendingObjectives.current) setObjectivePending(false);
    }
  }, sessionId: () => currentTarget.current.sessionId }));
  useEffect(() => {
    if (connected) agent.observeNative();
    return () => agent.close();
  }, [agent, connected, state.connectionEpoch]);
  const previousAgentSession = useRef(state.activeSessionId);
  useEffect(() => {
    agent.changeSession(previousAgentSession.current, state.activeSessionId);
    modelDiscovery.notifySelection();
    setAgentError(null);
    previousAgentSession.current = state.activeSessionId;
  }, [agent, state.activeSessionId, modelDiscovery.notifySelection]);
  const sendWithAgent = useCallback(async (objective: string): Promise<boolean> => {
    if (preparingPlan.current) return false;
    pendingObjectives.current++;
    setObjectivePending(true);
    try {
      setAgentError(null);
      const accepted = await agent.submitObjective(objective).catch(() => {
        setAgentError("Could not start the workspace agent. Your draft was kept. Try again or reopen Codypendent.");
        return false;
      });
      if (accepted) {
        setFocusDecision(null);
        setFollowLatestRequest((request) => request + 1);
      }
      return accepted;
    } finally {
      pendingObjectives.current--;
      if (!pendingObjectives.current) setObjectivePending(false);
    }
  }, [agent]);
  const modelRecovery = useModelRecovery({
    snapshot: () => ({ connected, epoch: state.connectionEpoch, sessionId: state.activeSessionId,
      attached: state.sessionAttachmentConfirmed, attaching: state.attachingSessionId !== null,
      running: state.isRunning, draftRevision: draftRevision.current, modelRevision: modelRevision.current,
      model: selectedModel.current, repository: repository?.path ?? null,
      mode: runDefaultsLabel?.split(" mode")[0] ?? "Build", view: currentView }),
    submit: sendWithAgent,
    discover: async () => shellAvailable() ? localConfigClient.discoverModels?.() : undefined,
    models: () => localConfigClient.listModels(),
    stage: async (model, current) => {
      if (!current()) return;
      await localConfigClient.setRunModel(model);
      if (!current()) return;
      selectedModel.current = model;
      setRunDefaultsLabel((label) => `${label?.split(" mode")[0] ?? "Build"} mode · ${model}`);
    },
  });
  const sendObjective = modelRecovery.submit;
  const pins = usePins(repository?.path ?? null, state.activeSessionId);
  const ask = useCallback((text: string) => {
    revealAgent();
    changeComposerDraft([liveDraft.current, text].filter(Boolean).join("\n\n"));
    selectView("sessions");
    setComposerFocusRequested(true);
  }, [changeComposerDraft, selectView, revealAgent]);
  const context = useContextShelf({ repo:repository?.path, id:state.activeSessionId, draft:composerDraft,
    change:changeComposerDraft, reveal:()=>ask(""), transport, sessions:state.sessions, open:openSourceFile });
  usePanelActions(repository?.path ?? null, ask, openPane, state.isRunning, state.activeRunId);
  useChatWindow({
    repository: repository?.path ?? null,
    sessionId: connected && !state.attachingSessionId && state.sessionAttachmentConfirmed ? state.activeSessionId : null,
    title: state.activeSessionTitle ?? "New chat", transcript: state.transcript, running: state.isRunning, ask,
  });
  const reply = useMemo(() => completedReply(state), [state]);
  const completedPlan = reply?.plan ?? null;
  const feedback = reply?.feedbackItemId && !objectivePending && !modelRecovery.status ? {
    itemId: reply.feedbackItemId,
    rate: (rating: "good" | "bad") => {
      if (!submitTarget.sessionId || currentTarget.current !== submitTarget || pendingObjectives.current || preparingPlan.current) return;
      void submit(`feedback: ${rating}`, submitTarget.sessionId);
    },
  } : undefined;
  useEffect(() => { setPlanPreparationError(null); }, [completedPlan?.runId, state.activeSessionId]);
  const planBoundary = useMemo(() => ({}), [state.connectionEpoch, state.status, state.activeSessionId,
    state.attachingSessionId, state.sessionAttachmentConfirmed, repository?.path, viewIdentity.current]);
  const livePlanContext = useRef({ boundary: planBoundary, candidate: completedPlan, draftRevision: draftRevision.current,
    modelRevision: modelRevision.current, model: selectedModel.current, pending: objectivePending });
  livePlanContext.current = { boundary: planBoundary, candidate: completedPlan, draftRevision: draftRevision.current,
    modelRevision: modelRevision.current, model: selectedModel.current, pending: objectivePending };
  const preparePlan = async () => {
    const captured = livePlanContext.current;
    if (!captured.candidate || captured.pending || pendingObjectives.current || preparingPlan.current || !shellAvailable()) return;
    const identity = `${captured.candidate.sessionId}:${captured.candidate.runId}`;
    if (preparedPlan === identity) return;
    const current = () => {
      const latest = livePlanContext.current;
      return latest.boundary === captured.boundary && latest.candidate?.runId === captured.candidate?.runId &&
        latest.draftRevision === captured.draftRevision && latest.modelRevision === captured.modelRevision &&
        latest.model === captured.model && !latest.pending && !pendingObjectives.current;
    };
    preparingPlan.current = true;
    // A pre-stage read may still be waiting for the shell; it cannot describe the new defaults.
    defaultsReadGeneration.current++;
    setPlanPreparing(true);
    setPlanPreparationError(null);
    modelRecovery.cancel();
    let modeSaved = false;
    try {
      // Existing desktop semantics: stage Build for the next run, without starting one.
      await localConfigClient.setRunMode({ type: "Build" });
      modeSaved = true;
      if (!current()) return;
      await refreshRunDefaults(current, (defaults) => {
        if (defaults.mode.type !== "Build") {
          setPlanPreparationError("Build mode changed before preparation finished. Your draft was kept; try again.");
          return;
        }
        changeComposerDraft(liveDraft.current.length ? `Implement this plan.\n\n${liveDraft.current}` : "Implement this plan.");
        setPreparedPlan(identity);
        setComposerFocusRequested(true);
      });
    } catch {
      if (current()) setPlanPreparationError(modeSaved
        ? "Build mode was saved, but its settings could not be refreshed. Your draft was kept; try again."
        : "Could not prepare Build mode. Your draft was kept; try again.");
    } finally {
      preparingPlan.current = false;
      setPlanPreparing(false);
    }
  };
  const cancel = useCallback(() => { modelRecovery.cancel(); return cancelNative(); }, [cancelNative, modelRecovery.cancel]);
  const pauseRun = useCallback(() => { modelRecovery.cancel(); return pauseNativeRun(); }, [pauseNativeRun, modelRecovery.cancel]);
  const desktopContext: DesktopContext = {
    view: currentView, appearance, repository: repository?.path ?? null,
    sessionId: state.activeSessionId, runId: state.activeRunId,
    selectedModel: selectedModel.current, mode: runDefaultsLabel?.split(" mode")[0] ?? "Build", draftLength: composerDraft.length,
    title: state.activeSessionTitle ?? "New chat",
  };
  const desktopTools = useDesktopTools(connected, state.sessionAttachmentConfirmed ? state.activeSessionId : null, desktopContext, {
    context: () => desktopContext,
    terminal: (request, signal) => {
      if (!repository || !isTerminalShared(repository.path)) throw new Error("Open Terminal and enable sharing for this repository first.");
      if (String(desktopContext.mode).toLowerCase() !== "build" && request.action !== "read") throw new Error("Terminal input requires Build mode.");
      openPane("terminal");
      return requestTerminal(repository.path, request, signal);
    },
    navigate: (view, tool) => {
      if (!NAV_GROUPS.some((group) => group.views.some(([candidate]) => candidate === view))) throw new Error("Unknown workspace page.");
      selectView(view as DesktopView);
      if (tool) setPane(tool);
    },
    focusComposer: () => { selectView("sessions"); setComposerFocusRequested(true); },
    draft: () => liveDraft.current,
    setDraft: (text, expected) => {
      if (liveDraft.current !== expected) throw new Error("Your draft changed. Read it again before preparing a replacement.");
      changeComposerDraft(text);
    },
    setAppearance: (value) => {
      if (value !== "system" && value !== "light" && value !== "dark") throw new Error("Unknown appearance.");
      setAppearance(value);
    },
    searchChats: async (query) => {
      if (!transport?.searchSessions) throw new Error("Chat search is unavailable.");
      return transport.searchSessions(query);
    },
    listModels: () => localConfigClient.listModels(),
    listProviders: () => localConfigClient.listProviders(),
    listSkills: async () => { if (!knowledge) throw new Error("Skills are unavailable."); return knowledge.listSkills(); },
    listDocuments: async () => { if (!knowledge) throw new Error("Documents are unavailable."); return knowledge.listDocuments(); },
    listMemory: async () => { if (!knowledge) throw new Error("Memory is unavailable."); return knowledge.listMemories(); },
    openFile: openSourceFile,
  });
  useEffect(() => { agent.setState(desktopContext); }, [agent, currentView, appearance, repository?.path, state.activeSessionId, state.activeSessionTitle, state.activeRunId, runDefaultsLabel, composerDraft.length]);
  /** A failure card's Retry: the same objective, a new run. */
  const retryObjective = useCallback(
    (objective: string, runId?: string, useSelection = false) => {
      if (runId && state.activeSessionId && state.info?.repository) {
        void submit(objective, state.activeSessionId, runId, useSelection);
      } else void sendObjective(objective);
    },
    [sendObjective, submit, state.activeSessionId, state.info],
  );
  const reject = useCallback(
    (approvalId: string) => resolveApproval(approvalId, "reject"),
    [resolveApproval],
  );

  const knowledgeScope = useMemo(
    () => ({ epoch: state.connectionEpoch, session: state.activeSessionId }),
    [state.connectionEpoch, state.activeSessionId],
  );
  const liveScope = useRef(knowledgeScope);
  liveScope.current = knowledgeScope;
  const scopedRead = useCallback(
    <T,>(
      fetcher: (() => Promise<T[]>) | undefined,
      commands: readonly string[],
      set: React.Dispatch<React.SetStateAction<Loaded<T>>>,
    ) => {
      const startedUnder = liveScope.current;
      return read(fetcher, commands, set, () => liveScope.current === startedUnder);
    },
    [],
  );

  const loadSkills = useCallback(
    () =>
      scopedRead(knowledge && (() => knowledge.listSkills()), REQUIRED_COMMANDS.skills, setSkills),
    [knowledge, scopedRead],
  );
  const loadMemories = useCallback(
    () =>
      scopedRead(
        knowledge && (() => knowledge.listMemories()),
        REQUIRED_COMMANDS.memories,
        setMemories,
      ),
    [knowledge, scopedRead],
  );
  const loadLearnings = useCallback(
    () =>
      scopedRead(
        knowledge && (() => knowledge.listLearnings()),
        REQUIRED_COMMANDS.learnings,
        setLearnings,
      ),
    [knowledge, scopedRead],
  );
  const loadDocs = useCallback(
    () =>
      scopedRead(knowledge && (() => knowledge.listDocuments()), REQUIRED_COMMANDS.docs, setDocs),
    [knowledge, scopedRead],
  );
  const loadPlugins = useCallback(
    () =>
      read(knowledge && (() => knowledge.listUiPlugins()), REQUIRED_COMMANDS.plugins, setPlugins),
    [knowledge],
  );

  /**
   * The post-boot first-run gate — the desktop's
   * `apply_post_boot_onboard_gate` (`crates/cli/src/tui.rs`).
   *
   * It runs ONCE, reads the three setup conditions from the shell, and opens
   * the setup surface only when one of them is PROVEN to block a run. Three
   * things it deliberately does not do:
   *
   * - It does not run outside the Tauri shell. There is no `models.toml` to
   *   read from a browser tab, and opening a setup wizard there would assert
   *   something about files this build never opened.
   * - It does not open on a failed read. `shouldOpenOnboarding` sees only the
   *   answers; a rejection leaves the app exactly where it was.
   * - It does not override the operator. `skipOnboarding` is their explicit
   *   "stop doing this", and `chosenView` covers the case where they navigated
   *   while the read was in flight.
   */
  useEffect(() => {
    if (skipOnboarding || !shellAvailable() || !connected || !modelDiscoveryReady) {
      return;
    }
    let cancelled = false;
    void readOnboardingStatus()
      .then((status) => {
        if (!cancelled && !chosenView.current && shouldOpenOnboarding(status)) {
          setCurrentView("onboarding");
        }
      })
      // We could not find out whether setup is needed, which is not the same
      // as finding out that it is. Say nothing rather than nag.
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
    // Mount-only: this is a boot decision, not a subscription. `skipOnboarding`
    // is read at mount; toggling it later must not re-open the surface.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [skipOnboarding, connected, modelDiscoveryReady]);

  /**
   * The repository selection and the council roster, read from the shell.
   *
   * Both are local configuration, so they are readable whether or not a daemon
   * is up. A read that FAILS leaves `repository` at `null` only when the shell
   * itself answered "none selected"; a thrown error leaves it `undefined`, and
   * the Repository panel — which does its own read and holds its own three-way
   * status — is where that distinction is shown to the operator.
   */
  useEffect(() => {
    let cancelled = false;
    if (!transport?.currentRepository) {
      return;
    }
    void transport
      .currentRepository()
      .then((selection) => {
        if (!cancelled && !projectChange.current && repositoryRef.current === undefined) {
          acceptRepository(selection);
        }
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, [transport, acceptRepository]);

  useEffect(() => {
    let cancelled = false;
    if (!transport?.listCouncils) {
      return;
    }
    void transport
      .listCouncils()
      .then((councils) => {
        if (!cancelled) {
          setCouncilNames(councils.map((council) => council.name));
        }
      })
      // A failure leaves the name list `undefined` — "we do not know" — so the
      // run panel offers no suggestions rather than an empty roster that would
      // read as "you have configured none".
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, [transport]);

  const knownScope = useRef(knowledgeScope);
  useEffect(() => {
    if (knownScope.current === knowledgeScope) {
      return;
    }
    knownScope.current = knowledgeScope;
    setSkills(unloaded);
    setMemories(unloaded);
    setLearnings(unloaded);
    setDocs(unloaded);
    setDocsNotice(null);
    setMemoryNotice(null);
  }, [knowledgeScope]);

  // Each surface reads once, the first time it is opened. An unavailable
  // surface is not retried automatically — its Refresh button is the retry,
  // and only exists when there is a transport that could answer.
  useEffect(() => {
    if (currentView === "skills" && skills.status === "unloaded") {
      void loadSkills();
    } else if (currentView === "memory") {
      if (memories.status === "unloaded") {
        void loadMemories();
      }
      if (learnings.status === "unloaded") {
        void loadLearnings();
      }
    } else if (currentView === "docs" && docs.status === "unloaded") {
      void loadDocs();
    } else if (currentView === "plugins" && plugins.status === "unloaded") {
      void loadPlugins();
    }
  }, [
    currentView,
    skills.status,
    memories.status,
    learnings.status,
    docs.status,
    plugins.status,
    loadSkills,
    loadMemories,
    loadLearnings,
    loadDocs,
    loadPlugins,
  ]);

  const commands = extensionCommands(library);
  const runExtension = useCallback((slash: string, args = "", replace = false) => {
    const command = extensionCommands(library).find(c => c.slash === slash);
    if (!command) return;
    if (command.pane) {
      if (replace) changeComposerDraft(args);
      openPane(command.pane);
      return;
    }
    let prompt: string;
    try { prompt = expandCommand(command, args); }
    catch (error) {
      setAgentError(error instanceof Error ? error.message : "Could not expand this command.");
      return;
    }
    changeComposerDraft([replace ? "" : liveDraft.current, prompt].filter(Boolean).join("\n\n"));
    selectView("sessions");
    setComposerFocusRequested(true);
  }, [changeComposerDraft, library, selectView, openPane]);

  // ⌘K / Ctrl-K anywhere; `/` only when the focus is not a text field, so it
  // still types a slash in the composer.
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.isComposing || event.defaultPrevented || iconPickerOpen) return;
      if ((event.metaKey || event.ctrlKey) && blockingModalOpen()) return;
      if (event.ctrlKey && event.shiftKey && !event.metaKey && !event.altKey) {
        const key = "Ctrl+Shift+" + event.code.replace(/^(Key|Digit)/, "");
        const cmd = extensionCommands(library).find(entry => entry.shortcut === key);
        if (cmd) {
          event.preventDefault();
          if (!event.repeat) runExtension(cmd.slash);
          return;
        }
      }
      if ((event.ctrlKey || event.metaKey) && event.shiftKey && !event.altKey && event.code === "KeyF") {
        event.preventDefault();
        if (!event.repeat) openPane("search");
        return;
      }
      if (event.ctrlKey && event.code === "Backquote") {
        event.preventDefault();
        if (!event.repeat) openPane(event.shiftKey ? "tui" : "terminal");
        return;
      }
      if ((event.metaKey || event.ctrlKey) && event.code === "Backslash") {
        event.preventDefault();
        setPane(null);
        return;
      }
      if ((event.metaKey || event.ctrlKey) && !event.altKey && !event.shiftKey && event.key.toLowerCase() === "n") {
        event.preventDefault();
        startNewChat();
        return;
      }
      if ((event.metaKey || event.ctrlKey) && !event.altKey && event.key.toLowerCase() === "b") {
        event.preventDefault();
        toggleSidebar();
        return;
      }
      if ((event.metaKey || event.ctrlKey) && !event.altKey) {
        const key = event.key.toLowerCase();
        const symbols = event.shiftKey && key === "o";
        if (ide && (symbols || (key === "p" && !event.shiftKey))) {
          event.preventDefault();
          if (!event.repeat) findFile(symbols ? "@" : "");
          return;
        }
        if (key === "k" || (event.shiftKey && key === "p")) {
          event.preventDefault();
          openPalette();
          return;
        }
      }
      if (event.key === "Escape") {
        // Escape closes the TOPMOST thing, and only that. It used to fall
        // straight through to `goBack`, so dismissing the cancel dialog also
        // navigated the view away underneath it, and pressing Escape over a
        // modal with no handler of its own left a destructive dialog floating
        // on a screen the operator had just left.
        //
        // `paletteOpen` and the rest are read here, not inside a setter's
        // updater — StrictMode double-invokes updaters and `goBack` pops
        // history, which is how Escape once walked back two views at a time.
        if (shortcutsOpen) {
          setShortcutsOpen(false);
          return;
        }
        if (paletteOpen) {
          setPaletteOpen(false);
          return;
        }
        if (cancelPending) {
          // `ConfirmCancel` has its own Escape handler and no
          // `stopPropagation`, so both fired: it dismissed AND the view moved.
          setCancelTarget(null);
          return;
        }
        if (currentView === "council" && buildingCouncil) {
          setBuildingCouncil(false);
          return;
        }
        // Editing text is not a navigation gesture. Escape in a textarea used
        // to leave the view mid-edit and lose what was typed.
        const target = event.target as HTMLElement | null;
        if (
          target instanceof HTMLInputElement ||
          target instanceof HTMLTextAreaElement ||
          target?.isContentEditable === true
        ) {
          return;
        }
        goBack();
        return;
      }
      const target = event.target as HTMLElement | null;
      const typing =
        target instanceof HTMLInputElement ||
        target instanceof HTMLTextAreaElement ||
        target?.isContentEditable === true;
      if (event.key === "/" && !typing) {
        event.preventDefault();
        openPalette();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [library, runExtension, iconPickerOpen, paletteOpen, goBack, cancelPending, currentView, buildingCouncil, shortcutsOpen, openPalette, findFile, toggleSidebar, startNewChat, ide, openPane, setPane]);

  const handleNavigateInbox = async (deepLink: InboxDeepLink, entry: InboxEntry) => {
    const epoch = liveScope.current.epoch;
    const originView = viewIdentity.current;
    if (deepLink.type === "Session" || deepLink.type === "Run") {
      if (!await selectSession(deepLink.session_id)) throw new Error("Could not open this session. Retry after reconnecting.");
      if (liveScope.current.epoch !== epoch || viewIdentity.current !== originView) return;
      setFocusDecision(null);
      setCurrentView("sessions");
    } else if (deepLink.type === "Approval" || deepLink.type === "Question") {
      const id = deepLink.type === "Approval" ? deepLink.approval_id : deepLink.question_id;
      const sessionId = entry.source.session_id;
      if (sessionId) {
        if (!await selectSession(sessionId)) throw new Error("Could not open the session that owns this request. Retry after reconnecting.");
      } else if (!state.transcript.some((item) => deepLink.type === "Approval" ? item.approvalId === id : item.questionId === id)) {
        throw new Error("This inbox entry does not identify its session. Open the owning session from the session library to review the request.");
      }
      if (liveScope.current.epoch !== epoch || viewIdentity.current !== originView) return;
      setFocusDecision(`${deepLink.type}:${id}`);
      setCurrentView("sessions");
    } else if (deepLink.type === "Workflow") {
      setCurrentView("workflow");
    } else if (deepLink.type === "Plugin") {
      setCurrentView("plugins");
    } else if (deepLink.type === "Repository") {
      setCurrentView("repository");
    }
  };

  /** Run a mutation, surface its outcome sentence, then re-read the list. */
  const applyMutation = async (
    run: () => Promise<string | void>,
    setNotice: (notice: string | null) => void,
    reload: () => Promise<void>,
    stillCurrent: () => boolean = () => true,
  ) => {
    try {
      const outcome = await run();
      if (!stillCurrent()) return;
      setNotice(typeof outcome === "string" && outcome.length > 0 ? outcome : null);
    } catch (error) {
      // A refused mutation is an outcome, not an absence: say what happened
      // and leave the list showing what the daemon last actually reported.
      if (!stillCurrent()) return;
      setNotice(describe(error));
    }
    await reload();
  };
  const applyScopedMutation = (...args: Parameters<typeof applyMutation>) => {
    const scope = liveScope.current;
    return applyMutation(args[0], args[1], args[2], () => liveScope.current === scope);
  };

  const paletteEntries: PaletteEntry[] = [
    { id: "action:new-session", title: "New chat", description: objectivePending ? "wait for your message to send" : state.isRunning ? "finish or cancel the current run first" : "start a separate conversation and keep your unsent draft", key: "⌘N / Ctrl-N", group: "Run" },
    {
      id: "view:onboarding",
      title: "Get started",
      description:
        "check your detected models and workspace",
      key: "—",
      group: "Setup",
    },
    {
      id: "view:repository",
      title: "Repository",
      description: "choose the project to work on",
      key: "—",
      group: "Setup",
    },
    {
      id: "view:sessions",
      title: "Chat",
      description: "return to your conversation",
      key: "—",
      group: "Run",
    },
    {
      id: "view:inbox",
      title: "Inbox",
      description: "review updates and requests waiting for you",
      key: "—",
      group: "Run",
    },
    {
      id: "view:analytics",
      title: "Usage",
      description: "review usage and measured results",
      key: "—",
      group: "Run",
    },
    {
      id: "view:context",
      title: "Context",
      description: "view detailed token usage breakdown for the active run",
      key: "—",
      group: "Run",
    },
    {
      id: "view:library",
      title: "All chats",
      description: "search every session and rename, pin, archive, or export one",
      key: "—",
      group: "Run",
    },
    ...(canControlRun
      ? [
          {
            id: "action:steer",
            title: "Steer run",
            description: "redirect the live run without killing it",
            key: "—",
            group: "Run",
          },
        ]
      : []),
    ...(canControlRun
      ? [
          {
            id: "action:cancel",
            title: "Cancel run",
            description: "confirm, then cancel the selected run",
            key: "—",
            group: "Run",
          },
        ]
      : []),
    {
      id: "action:shortcuts",
      title: "Keyboard shortcuts",
      description: "every key the desktop app answers to, in one card",
      key: "—",
      group: "Session",
    },
    {
      id: "view:workflow",
      title: "Workflows",
      description: "start a workflow and follow its progress",
      key: "—",
      group: "Workflow",
    },
    {
      id: "view:board",
      title: "Task board",
      description: "create, assign, and move repository backlog tasks in Kanban columns",
      key: "—",
      group: "Workflow",
    },
    {
      id: "view:blackboard",
      title: "Shared results",
      description: "inspect the workflow blackboard, shared evidence and open questions",
      key: "—",
      group: "Workflow",
    },
    {
      id: "view:docs",
      title: "Documents",
      description: `create, edit and publish workspace documents${knowledge ? "" : " (not in this build)"}`,
      key: "—",
      group: "Workspace",
    },
    {
      id: "view:skills",
      title: "Skills",
      description: `inspect registered skills and their permissions${knowledge ? "" : " (not in this build)"}`,
      key: "—",
      group: "Workspace",
    },
    {
      id: "view:memory",
      title: "Memory",
      description: `browse curated memories and their provenance${knowledge ? "" : " (not in this build)"}`,
      key: "—",
      group: "Workspace",
    },
    {
      id: "view:plugins",
      title: "Extensions",
      description: `manage verified workspace extensions${knowledge ? "" : " (not in this build)"}`,
      key: "—",
      group: "Workspace",
    },
    {
      id: "view:council",
      title: "Councils",
      description: "list, run, and manage persisted multi-model councils",
      key: "—",
      group: "Models",
    },
    {
      id: "view:councilResults",
      title: "Council results",
      description: "open durable council outcomes",
      key: "—",
      group: "Models",
    },
    ...paneCommands,
    { id: "action:studio-settings", title: "Studio settings", description: "Editor preferences, appearance and profile import or export", key: "—", group: "Appearance" },
    { id: "editor:discover", title: "Search code by intent", description: "Explore symbols, callers and likely tests using the code graph and local semantic search", key: "—", group: "Workspace" },
    { id: "editor:everywhere", title: "Search Everywhere", description: "files, classes, symbols and actions across workspace folders", key: "Double Shift", group: "Workspace" },
    ...(ide && repository ? [
      { id: "action:zen", title: desktop.zen ? "Exit Zen mode" : "Enter Zen mode", description: "Focus on the editor and hide the surrounding panes", key: "—", group: "Workspace" },
      { id: "editor:open", title: "Quick Open", description: "find a file by name or path and jump to a line", key: "⌘P / Ctrl-P", group: "Workspace" },
      { id: "editor:symbols", title: "Go to symbol", description: "search the current file outline", key: "⇧⌘O / Ctrl-Shift-O", group: "Workspace" },
    ] : []),
    { id: "appearance:app-icon", title: "Choose app icon", description: "Terminal Cat colours, Midnight and the original Fold logo", key: "—", group: "Appearance" },
    { id: "layout:workbench", title: "Layout: Workbench", description: "Show editor, terminal and agent together in an open repository", key: "—", group: "Appearance" },
    { id: "layout:classic", title: "Layout: Chat", description: "Focus on the conversation with one docked tool and a persistent sidebar", key: "—", group: "Appearance" },
    ...commands.map(cmd => ({ id: "ext:" + cmd.slash, title: cmd.slash, description: cmd.title, key: cmd.shortcut ?? "—", group: cmd.owner })),
    ...library.installed.filter(x => x.enabled && x.extension.panel).map(({ extension }) => ({
      id: "mod:" + extension.id, title: extension.panel!.title, description: extension.description, key: "—", group: "Workspace",
    })),
    { id: "action:sidebar", title: sidebarVisible ? "Hide sidebar" : "Show sidebar", description: "make more room for the current workspace", key: "⌘B / Ctrl-B", group: "Workspace" },
    ...(["system", "light", "dark"] as const).map((theme) => ({ id: `appearance:${theme}`, title: `Appearance: ${theme}`, description: theme === "system" ? "follow your operating system appearance" : `use the ${theme} appearance`, key: "—", group: "Appearance" })),
  ];

  const [layoutRequest, requestLayout] = useState<Layout | null>(null);
  const switchLayout = (layout: Layout) => {
    if (layout === desktop.layout) return;
    if (!canCloseWorkbench()) return;
    if (desktop.tui) {
      requestLayout(layout);
      return;
    }
    desktop.switchLayout(layout);
  };
  const runPaletteCommand = (id: string) => {
    setPaletteOpen(false);
    const actions = new Map<string, () => void>([
      ["editor:everywhere", () => searchEverywhere("all")],
      ["editor:discover", () => searchEverywhere("code")],
      ["editor:open", () => findFile("")], ["editor:symbols", () => findFile("@")],
      ["action:new-session", startNewChat], ["action:sidebar", toggleSidebar],
      ["action:studio-settings", () => showSettings(true)],
      ["action:zen", () => { selectView("sessions"); desktop.toggleZen(); }],
      ["action:steer", () => { selectView("sessions"); setSteeringTarget(runTarget); }],
      ["action:shortcuts", () => setShortcutsOpen(true)],
      ["action:cancel", () => { selectView("sessions"); setCancelTarget(runTarget); }],
      ["appearance:app-icon", () => setIconPickerOpen(true)],
      ["layout:classic", () => switchLayout("classic")],
      ["layout:workbench", () => switchLayout("workbench")],
    ]);
    const action = actions.get(id);
    if (action) { action(); return; }
    if (id.startsWith("ext:")) { runExtension(id.slice(4)); return; }
    if (id.startsWith("mod:")) { openPane(`mod:${id.slice(4)}`); return; }
    const tool = panes.find(name => id === "pane:" + name);
    if (tool) { openPane(tool); return; }
    if (id === "appearance:system" || id === "appearance:light" || id === "appearance:dark") {
      setAppearance(id.slice(11) as "system" | "light" | "dark"); return;
    }
    const view = id.startsWith("view:") ? (id.slice("view:".length) as DesktopView) : null;
    if (view) selectView(view);
  };

  const keys = useStudioKeys(runPaletteCommand, paletteEntries.map(c => c.id), commands.map(c => c.shortcut));
  const entries = paletteEntries.map(c => keys[c.id] ? { ...c, key: keys[c.id] } : c);

  useEffect(() => {
    if (!composerFocusRequested) return;
    if (ide && desktop.agent !== "split") { revealAgent(); return; }
    // Preparation can commit its draft before the mode-read promise unwinds.
    if (planPreparing) return;
    if (currentView !== "sessions" || paletteOpen || shortcutsOpen || blockingModalOpen()) {
      setComposerFocusRequested(false);
      return;
    }
    // Focus after the committed view and the palette's passive cleanup have
    // restored their DOM. Native menu actions must not wait for an animation
    // frame, which WebKit can defer while the window is being activated.
    document.querySelector<HTMLTextAreaElement>(".workspace-composer textarea:not(:disabled)")?.focus();
    setComposerFocusRequested(false);
  }, [composerFocusRequested, currentView, paletteOpen, shortcutsOpen, planPreparing, ide, desktop.agent, revealAgent]);

  useNativeDesktopActions((action) => {
    if (blockingModalOpen()) return;
    if (action === "choose-repository" || action === "settings" || action === "focus-composer") {
      setPaletteOpen(false);
      setShortcutsOpen(false);
    }
    if (action === "command-palette") openPalette();
    else if (action === "new-session") startNewChat();
    else if (action === "toggle-sidebar") toggleSidebar();
    else if (action === "choose-repository") selectView("repository");
    else if (action === "settings") selectView("models");
    else if (action === "focus-composer") {
      selectView("sessions");
      setComposerFocusRequested(true);
    }
  });

  useEffect(() => {
    if (ide && state.activity.kind === "waiting") revealAgent();
  }, [ide, state.activity.kind, revealAgent]);

  const companion = useCompanion({state,repo:repository?.path,transport,busy:objectivePending,send:sendObjective,
    steer,approve,reject,answer:answerQuestion,cancelRecovery:modelRecovery.cancel});
  const threadStatus=useThreadStatus(state);
  const [activityDisplay,setActivityDisplay]=useState("Standard");
  const [showSubscriptions,toggleSubscriptions]=useState(false);
  useEffect(()=>{
    const refresh=()=>void refreshRunDefaults(()=>true).catch(()=>undefined);
    window.addEventListener("cody-defaults-updated",refresh);
    return ()=>window.removeEventListener("cody-defaults-updated",refresh);
  },[refreshRunDefaults]);
  const focusProject = () => {
    selectView("sessions");
    setComposerFocusRequested(true);
  };
  const changeProject = async (
    choose: () => Promise<RepositorySelection | null>,
    clear = false,
  ): Promise<RepositorySelection | null> => {
    if (projectChange.current || pendingObjectives.current || state.isRunning || state.attachingSessionId) {
      throw Error("Finish the current run before switching projects.");
    }
    if (!canCloseWorkbench()) throw Error("Finish editing the current repository.");
    projectChange.current = true;
    setOpeningProject(true);
    try {
      const selection = await choose();
      if (!selection && !clear) return null;
      if (selection?.path === repositoryRef.current?.path && pendingProject === undefined &&
          (state.info?.repository === undefined || state.info.repository === (selection?.path ?? null))) return selection;
      setPendingProject(selection);
      if (!newSession()) throw Error("Finish the current run before switching projects.");
      modelRecovery.cancel();
      setFocusDecision(null);
      setQueuePanel("auto");
      setSteeringTarget(null);
      await reconnect(selection?.path ?? null);
      acceptRepository(selection);
      setPendingProject(undefined);
      return selection;
    } finally {
      projectChange.current = false;
      setOpeningProject(false);
    }
  };
  const pickProject = () => changeProject(async () => {
    if (!transport?.pickRepository) throw Error("Open the desktop app to choose a repository.");
    return transport.pickRepository();
  });
  const startScratch = shellAvailable() && transport?.setRepository && !state.isRunning &&
    !objectivePending && state.attachingSessionId === null ? async () => {
    const selected = await changeProject(async () => {
      const path = await invoke<string>("scratch_checkout", { pageKey: requirePageKey() });
      return transport.setRepository!(path);
    });
    if (!selected) throw Error("Could not open scratch chat.");
    return selected;
  } : undefined;

  const openProject = async (choose: typeof pickProject) => {
    setAgentError(null);
    try {
      if (await choose()) focusProject();
    } catch (error) {
      selectView("sessions");
      setAgentError(error instanceof Error ? error.message : String(error));
    }
  };
  const projectBusy = openingProject || objectivePending || state.isRunning || state.attachingSessionId !== null;
  const projectStart = repository === null && transport?.pickRepository ? (
    <div className="project-welcome">
      <h2>What should we work on?</h2>
      <p>{startScratch ? "Add a project, or start without one." : "Add a project to get started."}</p>
      <div className="welcome-actions">
        <button type="button" className="welcome-primary" disabled={projectBusy} onClick={() => void openProject(pickProject)}>
          <Plus size={16} aria-hidden />Add project
        </button>
        {startScratch && <button type="button" disabled={projectBusy} onClick={() => void openProject(startScratch)}>
          <MessageSquareDashed size={16} aria-hidden />Start without a project
        </button>}
      </div>
    </div>
  ) : null;
  const bar = (
    <WorkspaceBar
      desktop={desktop} onLayout={switchLayout} onShowChat={() => selectView("sessions")}
      view={currentView}
      sidebarToggleRef={sidebarToggleRef}
      sessionTitle={state.activeSessionTitle}
      sessionId={connected ? state.activeSessionId : null}
      repository={repository?.path}
      connectionStatus={connectionPresentation}
      sidebarVisible={sidebarVisible}
      onToggleSidebar={toggleSidebar}
      appearance={appearance}
      onAppearanceChange={setAppearance}
      onTool={openPane}
      onOpenPalette={openPalette}
      onOpenRepository={() => selectView("repository")}
      onNewSession={startNewChat}
      newSessionDisabled={objectivePending || state.isRunning || state.attachingSessionId !== null}
    />
  );

  return (
    <ActivityPreference.Provider value={activityDisplay}><ThreadStatus.Provider value={threadStatus}><ReviewTurns.Provider value={{items:state.transcript,open:openSourceFile}}><AppIconProvider open={iconPickerOpen} setOpen={setIconPickerOpen}>
    {patchLink && <RunPatchDialog link={patchLink} onClose={() => setPatchLink(undefined)}
      onRead={connected && transport?.readArtifact ? readArtifact : undefined}
      onSave={connected && transport?.saveArtifact ? saveArtifact : undefined} />}
    <div className="workspace-shell" inert={iconPickerOpen || settingsOpen || !!patchLink} data-ide={ide} data-sidebar={sidebarVisible ? "visible" : "hidden"}>
      <Navigation
        hidden={!sidebarVisible}
        modal={compact && sidebarVisible && !paletteOpen && !shortcutsOpen}
        onClose={closeSidebar}
        restoreFocusFallback={sidebarToggleRef}
        sessions={state.sessions}
        activeSessionId={state.activeSessionId}
        onSelectSession={selectSessionFromNav}
        onSearchChats={connected && transport?.searchSessions ? searchAllChats : undefined}
        connectionStatus={connectionPresentation}
        statusDetail={state.detail}
        connectionInfo={state.info}
        currentView={currentView}
        onSelectView={selectView}
        unreadInboxCount={state.unreadInboxCount}
        onOpenPalette={openPalette}
        onNewSession={startNewChat}
        newSessionDisabled={objectivePending || state.isRunning || state.attachingSessionId !== null}
        unavailableViews={knowledge ? undefined : KNOWLEDGE_VIEWS}
      />
      {sidebarVisible && <button className="workspace-sidebar-scrim" type="button" aria-label="Close sidebar" onClick={toggleSidebar} />}

      {layoutRequest && <div role="alert" className="layout-confirmation">
        <strong>Switching layouts will close the TUI. Terminal shells will keep running.</strong>
        <button type="button" onClick={() => requestLayout(null)}>Keep current layout</button>
        <button type="button" onClick={() => { desktop.switchLayout(layoutRequest); requestLayout(null); }}>
          Close TUI and switch
        </button>
      </div>}
      <Workbench chatBar={bar} viewKey={currentView + ":" + viewRequest} chatInert={compact && sidebarVisible} conversation={currentView === "sessions"} studio={ide ? {
        desktop, bar, projectStart, view: currentView, title: state.activeSessionTitle ?? "New chat",
        status: connectionPresentation, unread: state.unreadInboxCount,
        transcript: state.transcript, waiting: state.activity.kind === "waiting", running: state.isRunning, inert: sidebarVisible,
        onView: selectView, onPalette: openPalette,
        finder: { query: fileQuery, setQuery: setFileQuery, onCommands: openPalette },
        onNew: startNewChat, newDisabled: objectivePending || state.isRunning || state.attachingSessionId !== null,
        onAsk: ask,
      } : undefined} onAsk={ask} running={state.isRunning} runId={state.activeRunId}
        contextPanel={<PinnedContext key={JSON.stringify([repository?.path, state.activeSessionId])}
          board={pins} repository={repository?.path ?? null} active={pane === "pins"} transcript={state.transcript}
          usage={latestContextUsage(state.durableEvents, state.activeRunId)} />}
        onOpenSession={id => selectSessionFromNav(id as SessionId)} onCommand={runExtension}
        sessionId={connected && state.sessionAttachmentConfirmed ? state.activeSessionId : null} pane={pane} onChange={openPane} repository={repository?.path ?? null}
        onPlugins={() => { if (ide || setPane(null)) selectView("plugins"); }}
        onInspect={url => ask("Use browser.inspect with screenshot: true to check " + url + " and report what you see.")}>
      <main className="workspace-main" id="workspace-main" inert={compact && sidebarVisible}>
        {/*
          The connection state lives here, across every view, not in a sidebar
          corner: "not connected" changes what everything below can be trusted
          to mean. The banner also offers to START the daemon, which the shell
          never could before — every first launch used to be a raw socket error
          and a reconnect loop that could not succeed.
        */}
        {pendingProject !== undefined && (
          <div role="status" className="layout-confirmation">
            Sending paused until the workspace reconnects{pendingProject ? " to " + pendingProject.path : ""}.
            {!openingProject && <button type="button" onClick={() => void reconnect(pendingProject?.path ?? null).catch(() => undefined)}>Reconnect</button>}
          </div>
        )}
        <ConnectionBanner
          status={connectionPresentation}
          detail={state.detail}
          hasTransport={transport !== null}
          canStart={Boolean(transport?.startDaemon)}
          onStart={startWorkspace}
          // The rejection is already on screen: a failed attempt dispatches
          // `connect-failed`, which is what this banner renders. Catching it
          // keeps the promise from surfacing as an unhandled rejection — which
          // would reach global error reporting and fail UI tests — while
          // telling the operator nothing they are not already being told.
          onRetry={() => {
            void reconnect().catch(() => undefined);
          }}
          launchStatus={launchStatus}
        />

        {(state.error || agentError) && (
          // Hoisted above the per-view blocks: `command-failed` fires from a
          // dozen call sites reachable from EVERY view (inbox acks, analytics
          // queries, approvals), and the banner used to render only inside
          // the Sessions view — an error earned elsewhere was invisible.
          <div
            role="alert"
            style={{
              padding: "8px 24px",
              background: "var(--cody-danger-bg)",
              borderBottom: "1px solid var(--cody-danger)",
              color: "var(--cody-danger-text)",
              fontSize: 12,
              display: "flex",
              justifyContent: "space-between",
              alignItems: "center",
              gap: 12,
            }}
          >
            <span>{state.error || agentError}</span>
            <button
              aria-label="Dismiss error"
              onClick={state.error ? dismissError : () => setAgentError(null)}
              style={{
                background: "transparent",
                border: "none",
                color: "var(--cody-danger-text)",
                cursor: "pointer",
                fontSize: 14,
                lineHeight: 1,
              }}
            >
              ×
            </button>
          </div>
        )}

        {/*
          Where you are and the way back, on every view but the working
          surface. Escape has always walked the view history; this is the
          first time the screen says so.
        */}
        {currentView !== "sessions" && <ViewBar view={currentView} onBack={goBack} />}

        <StartupModelDiscovery
          pending={connected && modelDiscovery.pending}
          error={connected ? modelDiscovery.error : null}
          onRetry={modelDiscovery.retry}
          emptyCatalog={connected && modelDiscovery.settled && modelDiscovery.error === null && !modelDiscovery.configuredModels}
          onManageModels={() => selectView("models")}
        />
        <ViewBoundary key={currentView} label={viewLabel(currentView)}>
        <React.Suspense fallback={<div className="workspace-loading" role="status">Opening workspace…</div>}>
        {currentView === "sessions" && (
          <>
            {modelRecovery.status && <div role="status" style={{ padding: "10px 24px", color: "var(--cody-text-muted)", fontSize: 13 }}>{modelRecovery.status}</div>}
            <Transcript
              feedback={feedback}
              recoveredRuns={modelRecovery.recoveredRuns}
              key={state.activeSessionId}
              commandActions={commandActions}
              focusDecision={focusDecision}
              followLatestRequest={followLatestRequest}
              onReadArtifact={connected && transport?.readArtifact ? readArtifact : undefined}
              onSaveArtifact={connected && transport?.saveArtifact ? saveArtifact : undefined}
              onOpenFile={connected && transport?.openWorkspace && repository?.path ? openSourceFile : undefined}
              items={state.transcript}
              connectionStatus={connectionPresentation}
              statusDetail={state.detail}
              onApprove={connected ? approve : undefined}
              onReject={connected ? reject : undefined}
              activity={state.activity}
              onRetry={connected && projectReady && !state.isRunning ? retryObjective : undefined}
              projectStart={ide ? null : projectStart}
              onOpenView={selectView}
              onResolveQuestion={connected ? answerQuestion : undefined}
            />
            {steeringOpen && (
              <Steering
                runId={state.activeRunId}
                events={state.durableEvents}
                onSteer={steer}
                canSteer={canControlRun}
                unavailableDetail={
                  connected
                    ? "The daemon has not named a run id for this session, so there is nothing to steer."
                    : state.detail
                }
                onClose={() => setSteeringTarget(null)}
              />
            )}
            {queueVisible && (
              <PromptQueue
                prompts={state.pendingPrompts}
                canMutate={canQueuePrompts}
                unavailableDetail={
                  connected
                    ? state.attachingSessionId !== null
                      ? `Session ${state.attachingSessionId} is still attaching, so queue changes are temporarily unavailable.`
                      : !state.sessionAttachmentConfirmed
                        ? "The current connection has not confirmed a session attachment, so queue changes are unavailable. Reopen the session or start a new one."
                      : state.activeSessionId === null
                        ? "No session is attached, so there is no queue to change — open or start a session first."
                        : "This build's bridge does not offer the prompt-queue commands."
                    : state.detail
                }
                error={state.promptQueueError}
                actions={promptQueueActions}
                onClose={() => setQueuePanel("dismissed")}
              />
            )}
            {completedPlan && !objectivePending && shellAvailable() && preparedPlan !== `${completedPlan.sessionId}:${completedPlan.runId}` && (
              <PlanHandoff preparing={planPreparing} error={planPreparationError} onPrepare={() => void preparePlan()} />
            )}
            {!!pins.pins.length && <button type="button" className="context-indicator" onClick={() => openPane("pins")}>
              {pins.pins.length} pinned · ~{estimate(pins.suffix)} tokens · Review
            </button>}
            <div className="context-shelf context-bar">
              <div className="context-tools"><SessionActions state={state} ask={ask} level={activityDisplay} change={setActivityDisplay}/>
                {shellAvailable() && <><button type="button" aria-expanded={showSubscriptions} onClick={()=>toggleSubscriptions(!showSubscriptions)}>Subscriptions</button>{companion}</>}
              </div>
              {showSubscriptions && <SubscriptionPanel/>}
              {context.shelf}
            </div>
            <Composer
              approvalPicker={shellAvailable() ? <ApprovalModePicker repository={repository?.path} sessionId={state.activeSessionId} /> : undefined}
              statusLabel={runDefaultsLabel}
              onOpenModels={() => selectView("models")}
              modelPicker={shellAvailable() ? <RunModelPicker label={modelLabel(selectedModel.current ?? "model: daemon chooses")}
                catalogRevision={modelDiscovery.catalogRevision} discoveryPending={modelDiscovery.pending}
                onManage={() => selectView("models")}
                onPinned={model => {
                  modelRecovery.cancel();
                  const revision = ++modelRevision.current;
                  const view = viewIdentity.current;
                  defaultsReadGeneration.current++;
                  selectedModel.current = model;
                  modelDiscovery.notifySelection();
                  setRunDefaultsLabel(label => `${label?.split(" · ")[0] ?? "Choose mode"} · ${model ?? "model: daemon chooses"}`);
                  void refreshRunDefaults(() => modelRevision.current === revision && viewIdentity.current === view).catch(() => undefined);
                }} /> : undefined}
              onOpenMode={() => selectView("mode")}
              extensionCommands={commands}
              onExtension={(slash, args) => runExtension(slash, args, true)}
              draft={composerDraft}
              onDraftChange={changeComposerDraft}
              onDraftAccepted={acceptComposerDraft}
              onSend={text => context.send(text, objective => sendObjective(objective + pins.suffix))}
              activity={state.activity}
              usage={state.usage}
              onQueue={text => context.send(text, objective => queuePrompt(objective + pins.suffix))}
              canQueue={canQueuePrompts}
              queuedCount={state.pendingPrompts.length}
              queueOpen={queueVisible}
              onToggleQueue={connected ? () => setQueuePanel(queueVisible ? "dismissed" : "open") : undefined}
              onRequestCancel={() => setCancelTarget(runTarget)}
              isRunning={state.isRunning}
              disabled={!connected || !projectReady || state.attachingSessionId !== null || planPreparing}
              canCancel={canControlRun}
              canSteer={canControlRun}
              steeringOpen={steeringOpen}
              onToggleSteering={() => setSteeringTarget(steeringOpen ? null : runTarget)}
              lifecycle={lifecycle}
              onPause={() => void pauseRun()}
              onResume={() => void resumeRun()}
            />
          </>
        )}

        {atStake && state.activeRunId !== null && (
          <ConfirmCancel
            runId={state.activeRunId}
            objective={atStake.objective}
            startedAt={atStake.startedAt}
            onConfirm={() => {
              setCancelTarget(null);
              void cancel();
            }}
            onDismiss={() => setCancelTarget(null)}
          />
        )}

        {currentView === "inbox" && (
          <InboxView
            entries={state.inbox}
            onAcknowledge={acknowledgeInbox}
            onDismiss={dismissInbox}
            connected={connected}
            commandActions={commandActions}
            onNavigate={handleNavigateInbox}
            onRefresh={() => void loadInbox()}
            unavailable={state.inboxStatus === "unavailable" ? state.inboxDetail : null}
          />
        )}

        {currentView === "analytics" && (
          <AnalyticsDashboard
            connectionEpoch={state.connectionEpoch}
            onQueryAnalytics={connected ? queryAnalytics : undefined}
            onExportAnalytics={connected ? exportAnalytics : undefined}
            onSaveArtifact={connected && transport?.saveArtifact ? saveArtifact : undefined}
          />
        )}

        {currentView === "library" && (
          <SessionLibrary
            mutateSession={mutateSession}
            lastSessionChange={state.lastSessionChange}
            key={state.connectionEpoch}
            query={libraryQuery}
            onQueryChange={setLibraryQuery}
            focusRequest={libraryFocusRequest}
            transport={transport}
            unavailable={connected ? null : state.detail || "Connect to search your chats."}
            onOpenSession={(sessionId, title) => {
              modelRecovery.cancel();
              selectView("sessions");
              void selectSession(sessionId, title);
            }}
          />
        )}

        {currentView === "workflow" && (
          <WorkflowView
            key={repository?.path ?? "no-repository"}
            transport={transport}
            repository={repository?.path ?? null}
            onOpenRepository={() => selectView("repository")}
            launchMemory={workflowLaunchMemory}
            connectionEpoch={state.connectionEpoch}
            unavailable={connected ? null : state.detail}
            onOpenBlackboard={(workflowRunId) => {
              setBlackboardRunId(workflowRunId);
              setCurrentView("blackboard");
            }}
          />
        )}

        {currentView === "board" && (
          <KanbanView
            onOpenRepository={() => selectView("repository")}
            transport={transport}
            unavailable={transport ? null : state.detail}
            connectionEpoch={state.connectionEpoch}
          />
        )}

        {currentView === "blackboard" && (
          <BlackboardView
            transport={transport}
            workflowRunId={blackboardRunId}
            connectionEpoch={state.connectionEpoch}
            unavailable={transport ? null : state.detail}
          />
        )}

        {currentView === "context" && (
          <ContextView events={state.durableEvents} activeRunId={state.activeRunId} />
        )}

        {/* The code graph. Daemon-backed and PAGED: the panel sends its own
            limit on every read and renders the daemon's pre-limit totals, so a
            cut page never reads as the whole graph. */}
        {currentView === "edges" && (
          <EdgesView transport={transport} unavailable={transport ? null : state.detail}
            onOpenFile={connected && transport?.openWorkspace && repository?.path ? (file, line) => openSourceFile(file, line, null) : undefined} />
        )}

        {/* Backtrack reads the attached session's own ledger — the same durable
            events the transcript is built from — so its checkpoint list is
            daemon state, not a client-side history of what this window did. */}
        {currentView === "backtrack" && (
          <BacktrackView
            events={state.durableEvents}
            activeSessionId={state.activeSessionId}
            transport={transport}
            unavailable={transport ? null : state.detail}
            onOpenSession={(sessionId) => {
              setCurrentView("sessions");
              void selectSession(sessionId);
            }}
          />
        )}

        {/* First-run setup. Also local config — it reads models.toml,
            auth.json and the repository preference, never the daemon — and it
            routes to the four surfaces below rather than duplicating them. */}
        {currentView === "onboarding" && (
          <Onboarding
            onOpen={selectView}
            connected={connected}
            skipped={skipOnboarding}
            onSkip={(skipped) => {
              setOnboardingSkipped(skipped);
              setSkipOnboarding(skipped);
            }}
          />
        )}

        {/* Local-config surfaces. Each fetches its own data and renders its own
            unavailable state, so they take no props — see localConfig.ts. */}
        {currentView === "models" && (
          <ModelPicker
            catalogRevision={modelDiscovery.catalogRevision}
            onModelPinned={(model) => {
              modelRecovery.cancel();
              modelRevision.current++;
              selectedModel.current = model;
              modelDiscovery.notifySelection();
            }}
            initialProvider={pendingProvider}
            onInitialProviderUsed={() => setPendingProvider(null)}
          />
        )}
        {currentView === "providers" && (
          <ProviderPicker
            repositoryPath={repository?.path}
            onConnected={() => selectView("models")}
            // The page had no `onSelect`, so every click optional-chained into
            // nothing and the list looked inert. A chosen provider now opens the
            // add-model flow already on it, which is where its credential and
            // model details are entered.
            onSelect={(provider) => {
              setPendingProvider(provider);
              selectView("models");
            }}
          />
        )}
        {currentView === "keys" && <ApiKeys />}
        {currentView === "mode" && <ModePicker />}
        {currentView === "agentTools" && <AgentToolsView sessionId={state.sessionAttachmentConfirmed ? state.activeSessionId : null} connected={connected} error={desktopTools.error} onCompose={(text) => {
          if (!liveDraft.current) changeComposerDraft(text);
          selectView("sessions");
          setComposerFocusRequested(true);
        }} />}

        {currentView === "skills" && (
          <SkillsView skills={skills} onRefresh={knowledge && (() => void loadSkills())} />
        )}

        {currentView === "memory" && (
          <MemoryView
            memories={memories}
            learnings={learnings}
            notice={memoryNotice}
            onRefresh={
              knowledge &&
              (() => {
                setMemoryNotice(null);
                void loadMemories();
                void loadLearnings();
              })
            }
            onCorrectMemory={
              knowledge &&
              ((memoryId, statement) =>
                void applyScopedMutation(
                  () => knowledge.correctMemory(memoryId, statement),
                  setMemoryNotice,
                  loadMemories,
                ))
            }
            onForgetMemory={
              knowledge &&
              ((memoryId) =>
                void applyScopedMutation(
                  () => knowledge.forgetMemory(memoryId),
                  setMemoryNotice,
                  loadMemories,
                ))
            }
            onMutateLearning={
              knowledge &&
              ((id: string, revision: number, mutation: LearningMutation) =>
                void applyScopedMutation(
                  () => knowledge.mutateLearning(id, revision, mutation),
                  setMemoryNotice,
                  loadLearnings,
                ))
            }
          />
        )}

        {currentView === "docs" && (
          <DocsView
            docs={docs}
            notice={docsNotice}
            onRefresh={
              knowledge &&
              (() => {
                setDocsNotice(null);
                void loadDocs();
              })
            }
            onCreateDocument={
              knowledge &&
              ((title) =>
                void applyScopedMutation(
                  async () => {
                    await knowledge.createDocument(title);
                    return "document created";
                  },
                  setDocsNotice,
                  loadDocs,
                ))
            }
            onReplaceBlock={
              knowledge &&
              ((documentId, blockId, original, replacement) =>
                void applyScopedMutation(
                  async () => {
                    await knowledge.replaceDocumentBlock(
                      documentId,
                      blockId,
                      original,
                      replacement,
                    );
                    return "block replaced";
                  },
                  setDocsNotice,
                  loadDocs,
                ))
            }
            onDeleteBlock={
              knowledge &&
              ((documentId, blockId) =>
                void applyScopedMutation(
                  async () => {
                    await knowledge.deleteDocumentBlock(documentId, blockId);
                    return "block deleted";
                  },
                  setDocsNotice,
                  loadDocs,
                ))
            }
            onPublish={
              knowledge &&
              ((documentId: string, target: PublishTarget) =>
                void applyScopedMutation(
                  async () => {
                    const plan = await knowledge.publishDocument(documentId, target);
                    const files = plan.changed_files.length;
                    return (
                      `publish parked for approval: ${plan.git_action} to ${plan.target} ` +
                      `(${files} file${files === 1 ? "" : "s"}) — approve it from the Inbox or the session`
                    );
                  },
                  setDocsNotice,
                  loadDocs,
                ))
            }
          />
        )}

        {currentView === "plugins" && (
          <PluginsView
            plugins={plugins}
            notice={pluginNotice}
            onRefresh={
              knowledge &&
              (() => {
                setPluginNotice(null);
                void loadPlugins();
              })
            }
            onSmokeTest={
              knowledge &&
              ((pluginId) =>
                void applyMutation(
                  async () => {
                    await knowledge.smokeTestUiPlugin(pluginId);
                    return "smoke test requested";
                  },
                  setPluginNotice,
                  loadPlugins,
                ))
            }
            onEnable={
              knowledge &&
              ((pluginId, scope) =>
                void applyMutation(
                  async () => {
                    await knowledge.enableUiPlugin(pluginId, scope);
                    return `enable requested at ${scope} scope`;
                  },
                  setPluginNotice,
                  loadPlugins,
                ))
            }
            onApprove={
              knowledge &&
              ((pluginId, receipt) =>
                void applyMutation(
                  async () => {
                    await knowledge.approveUiPluginUpdate(pluginId, receipt);
                    return "update approved";
                  },
                  setPluginNotice,
                  loadPlugins,
                ))
            }
            onReject={
              knowledge &&
              ((pluginId, receipt) =>
                void applyMutation(
                  async () => {
                    await knowledge.rejectUiPluginUpdate(pluginId, receipt);
                    return "update rejected";
                  },
                  setPluginNotice,
                  loadPlugins,
                ))
            }
            onRevoke={
              knowledge &&
              ((pluginId) =>
                void applyMutation(
                  async () => {
                    await knowledge.revokeUiPlugin(pluginId);
                    return "plugin revoked";
                  },
                  setPluginNotice,
                  loadPlugins,
                ))
            }
          />
        )}

        {currentView === "repository" && (
          <RepoPicker
            onLoad={async () => {
              if (!transport?.currentRepository) throw Error("Open the desktop app to choose a repository.");
              if (pendingProject !== undefined) return repository ?? null;
              return repository ?? await transport.currentRepository();
            }}
            onPick={pickProject}
            onScratchReady={focusProject}
            onScratch={startScratch}
            onSetPath={transport?.setRepository && (async path => {
              const selection = await changeProject(() => transport.setRepository!(path));
              if (!selection) throw Error("Project was not selected.");
              return selection;
            })}
            onClear={transport?.clearRepository && (async () => {
              await changeProject(async () => { await transport.clearRepository!(); return null; }, true);
            })}
            activeProject={repository}
            baseline={projectReady && connected ? transport?.workspaceBaseline : undefined}
          />
        )}

        {currentView === "council" &&
          (buildingCouncil ? (
            <CouncilBuilder
              draft={councilDraft}
              onDraftChange={setCouncilDraft}
              configuredModels={configuredModelIds}
              onOpenModels={() => selectView("models")}
              onCreate={async (draft) => {
                if (!transport?.createCouncil) {
                  throw new Error(
                    "the shell does not expose `create_council`; run the desktop app rather than a browser tab",
                  );
                }
                return transport.createCouncil(draft);
              }}
              onCancel={() => setBuildingCouncil(false)}
              onCreated={(council) => {
                setCouncilNames((current) =>
                  current === undefined ? [council.name] : [...current, council.name],
                );
                setCouncilDraft(newCouncilDraft());
                setBuildingCouncil(false);
              }}
            />
          ) : (
            <CouncilBrowser
              onLoad={async () => {
                if (!transport?.listCouncils) {
                  throw new Error(
                    "the shell does not expose `list_councils`; run the desktop app rather than a browser tab",
                  );
                }
                const councils = await transport.listCouncils();
                setCouncilNames(councils.map((council) => council.name));
                return councils;
              }}
              onDelete={
                transport?.deleteCouncil &&
                (async (name) => {
                  await transport.deleteCouncil!(name);
                  setCouncilNames((current) =>
                    current?.filter((candidate) => candidate !== name),
                  );
                })
              }
              onCreate={() => { setCouncilDraft(newCouncilDraft()); setBuildingCouncil(true); }}
              onOpenResults={() => {
                councilRun.setCouncil("");
                selectView("councilResults");
              }}
              onRun={(name) => {
                councilRun.setCouncil(name);
                selectView("councilResults");
              }}
            />
          ))}

        {currentView === "councilResults" && (
          <CouncilResults
            runController={councilRun}
            councilNames={councilNames}
            repository={repository === undefined ? undefined : (repository?.path ?? null)}
            onOpenRepository={() => selectView("repository")}
            onLoad={async () => {
              if (!transport?.listCouncilResults) {
                throw new Error(
                  "the shell does not expose `list_council_results`; run the desktop app rather than a browser tab",
                );
              }
              return transport.listCouncilResults();
            }}
            onRun={
              transport?.runCouncil &&
              ((name, objective, onProgress) =>
                transport.runCouncil!(
                  name,
                  objective,
                  // The repository is the operator's selection, never a guess;
                  // passing `null` lets the shell refuse when none is chosen.
                  { repository: repository?.path ?? null, sessionId: state.activeSessionId },
                  onProgress,
                ))
            }
          />
        )}
        </React.Suspense>
        </ViewBoundary>
      </main>
      </Workbench>

      {shortcutsOpen && <ShortcutsCard onClose={() => setShortcutsOpen(false)} restoreFocusFallback={sidebarToggleRef} />}
      {settingsOpen && <StudioSettings close={() => showSettings(false)} run={runPaletteCommand}
        appearance={appearance} setAppearance={setAppearance}/>}
      {everywhere && <Everywhere discover={everywhere === "code"} ask={ask} key={repository?.path} repository={repository?.path} entries={entries} run={runPaletteCommand}
        close={() => searchEverywhere(undefined)} open={(root, point) => {
          if ((ide || canCloseWorkbench()) && openPane("files")) openFile(root, point.path, point.line + 1, point.character + 1);
        }} />}
      {paletteOpen && <CommandPalette
        open={true}
        restoreFocusFallback={sidebarToggleRef}
        entries={entries}
        onRun={runPaletteCommand}
        onClose={() => setPaletteOpen(false)}
      />}

      {connected && state.sessionAttachmentConfirmed && !state.attachingSessionId && state.activeSessionId && transport?.sendRemoteUi &&
        <ViewBoundary key={`${state.connectionEpoch}:${state.activeSessionId}`} label="interactive results">
          <React.Suspense fallback={null}>
            <RemoteUiHost transport={transport} sessionId={state.activeSessionId} />
          </React.Suspense>
        </ViewBoundary>}
    </div>
    </AppIconProvider></ReviewTurns.Provider></ThreadStatus.Provider></ActivityPreference.Provider>
  );
};
