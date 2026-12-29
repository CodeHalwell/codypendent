import React from "react";
import { ChatPopOut } from "./workbench/ChatWindow.js";
import { AppMark, useIconPicker } from "./AppIcon.js";
import { extra, type Tool } from "./workbench/preferences.js";
import { Blocks, FolderGit2, PanelLeft, Search, Monitor, Sun, Moon, ChevronDown, Plus, PanelBottom, PanelRight, PanelsTopLeft, Menu, FolderTree } from "lucide-react";
import type { DesktopLayout, Layout } from "./workbench/useDesktopLayout.js";
import type { Appearance } from "../useWorkspacePreferences.js";
import type { ConnectionStatus } from "../types.js";
import type { DesktopView } from "./Navigation.js";
import { shellAvailable } from "./localConfig.js";
import { WorkspaceLauncher } from "./WorkspaceLauncher.js";
import { viewLabel } from "./ViewBar.js";

interface WorkspaceBarProps {
  desktop?: DesktopLayout;
  onLayout?: (layout: Layout) => void;
  onShowChat?: () => void;
  onTool?: (tool: Tool) => void;
  sidebarToggleRef?: React.Ref<HTMLButtonElement>;
  view: DesktopView;
  sessionTitle?: string | null;
  sessionId?: string | null;
  repository?: string | null;
  connectionStatus: ConnectionStatus;
  sidebarVisible: boolean;
  onToggleSidebar: () => void;
  appearance: Appearance;
  onAppearanceChange: (appearance: Appearance) => void;
  onOpenPalette: () => void;
  onOpenRepository: () => void;
  onNewSession?: () => void;
  newSessionDisabled?: boolean;
}

function WorkspaceHeading({ workbench, view, sessionTitle, onShowChat }: Pick<WorkspaceBarProps, "view" | "sessionTitle" | "onShowChat"> & { workbench: boolean }) {
  return workbench ? <button type="button" className="ide-brand" onClick={onShowChat} title="Back to chat">
    <AppMark size={23} />
    <strong>Codypendent</strong>
  </button> : <div className="workspace-heading">
    <AppMark size={23} className="chat-mark" />
    <span className="workspace-title" title={view === "sessions" ? sessionTitle || "New chat" : viewLabel(view)}>
      {view === "sessions" ? sessionTitle || "New chat" : viewLabel(view)}
    </span>
  </div>;
}

function WorkbenchSwitches({ desktop, inChat, onShowChat }: {
  desktop: DesktopLayout; inChat: boolean; onShowChat?: () => void;
}) {
  const files = !desktop.pane || desktop.pane === "files";
  return <div className="ide-switches">
    <button type="button" aria-label="Toggle explorer" title="Toggle explorer"
      aria-pressed={inChat && files && desktop.agent !== "chat" && desktop.explorer}
      onClick={() => {
        onShowChat?.();
        if (inChat && files && desktop.agent !== "chat") desktop.setExplorer(v => !v);
        else desktop.setPane("files");
      }}><FolderTree size={17} /></button>
    <button type="button" aria-label="Toggle terminal" title="Toggle terminal (Ctrl + backtick)"
      aria-pressed={inChat && desktop.agent !== "chat" && desktop.terminal === "open"}
      onClick={() => {
        onShowChat?.();
        if (inChat && desktop.terminal === "open" && desktop.agent !== "chat") desktop.setTerminal("hidden");
        else desktop.setPane("terminal");
      }}><PanelBottom size={17} /></button>
    <button type="button" aria-label="Toggle agent" title="Toggle agent" aria-pressed={inChat && desktop.agent !== "tools"}
      onClick={() => {
        onShowChat?.();
        desktop.setAgent(current => current === "tools" || !inChat ? "split" : "tools");
      }}><PanelRight size={17} /></button>
  </div>;
}

function AppearanceMenu({ appearance, onAppearanceChange }: Pick<WorkspaceBarProps, "appearance" | "onAppearanceChange">) {
  const chooseIcon = useIconPicker();
  const AppearanceIcon = appearance === "system" ? Monitor : appearance === "light" ? Sun : Moon;
  return <label className="workspace-appearance" title="Appearance">
    <AppearanceIcon size={16} aria-hidden="true" />
    <select aria-label="Appearance" value={appearance} onChange={event => {
      if (event.target.value === "app-icon") chooseIcon();
      else onAppearanceChange(event.target.value as Appearance);
    }}>
      <option value="system">System</option><option value="light">Light</option><option value="dark">Dark</option>
      <option value="app-icon">App icon…</option>
    </select>
  </label>;
}

export const WorkspaceBar = React.memo(function WorkspaceBar({
  desktop, onLayout, onTool, onShowChat, view, sessionTitle, sessionId, repository, connectionStatus, sidebarVisible, sidebarToggleRef,
  onToggleSidebar, appearance, onAppearanceChange, onOpenPalette, onOpenRepository,
  onNewSession, newSessionDisabled,
}: WorkspaceBarProps) {
  const folder = repository?.split(/[\\/]/).filter(Boolean).at(-1);
  const workbench = desktop?.ide;
  const Sidebar = workbench ? Menu : PanelLeft;
  const inChat = view === "sessions";
  return (
    <header className="workspace-bar" data-connection={connectionStatus}>
      <button ref={sidebarToggleRef} className="workspace-icon-button" type="button" onClick={onToggleSidebar}
        aria-label={sidebarVisible ? "Hide sidebar" : "Show sidebar"} aria-expanded={sidebarVisible}
        title="Toggle sidebar (⌘B / Ctrl-B)"><Sidebar size={18} aria-hidden="true" /></button>
      <WorkspaceHeading workbench={!!workbench} view={view} sessionTitle={sessionTitle} onShowChat={onShowChat} />
      <button type="button" className="workspace-repository" onClick={onOpenRepository}
        title={repository ?? "Choose a repository"} aria-label={repository ? `Repository: ${repository}` : "Choose a repository"}>
        <FolderGit2 size={15} aria-hidden="true" />
        <span>{folder ?? "Choose repository"}</span><ChevronDown size={12} aria-hidden="true" />
      </button>
      {onNewSession && (!workbench || !inChat) && <button type="button" className="workspace-new-chat" onClick={onNewSession}
        disabled={newSessionDisabled} aria-label="New chat"
        title={newSessionDisabled ? "Finish or cancel the current run before starting a new chat" : "New chat (⌘N / Ctrl-N) · keeps your draft"}>
        <Plus size={15} aria-hidden="true" /><span>New chat</span>
      </button>}
      {shellAvailable() && <WorkspaceLauncher repository={repository} sessionId={sessionId} />}
      <button type="button" className="workspace-icon-button ide-command" onClick={onOpenPalette}
        aria-label="Search commands" title="Search commands (⌘K / Ctrl-K)"><Search size={16} aria-hidden="true" />
        <span>Search commands</span><kbd>⌘ K</kbd>
      </button>
      {desktop && !workbench && inChat && <div className="chat-actions"><ChatPopOut/></div>}
      {desktop && workbench && <WorkbenchSwitches desktop={desktop} inChat={inChat} onShowChat={onShowChat} />}
      {onTool && <label className="workspace-appearance" title="Developer tools">
        <Blocks size={16} aria-hidden/>
        <select value="" aria-label="Developer tools" onChange={e => onTool(e.target.value as Tool)}>
          <option value="" disabled>Developer tools</option>
          {Object.entries(extra).map(([key, name]) => <option key={key} value={key}>{name}</option>)}
        </select>
      </label>}
      <AppearanceMenu appearance={appearance} onAppearanceChange={onAppearanceChange} />
      {desktop && onLayout && <label className="workspace-appearance ide-layout" title="Desktop layout">
        <PanelsTopLeft size={16} aria-hidden />
        <span aria-hidden="true">{desktop.layout === "workbench" ? "Workbench" : "Chat"}</span>
        <ChevronDown size={12} aria-hidden />
        <select aria-label="Desktop layout" value={desktop.layout} onChange={e => onLayout(e.target.value as Layout)}>
          <option value="workbench">Workbench</option><option value="classic">Chat</option>
        </select>
      </label>}
    </header>
  );
});
