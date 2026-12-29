import { ExplorerHandle } from "./ExplorerHandle.js";
import { AgentDrop } from "./Layouts.js";
import { cats } from "./preferences.js";
import { ChatPopOut } from "./ChatWindow.js";
import { PopOut } from "./PanelWindows.js";
import { closeShells } from "./shellPool.js";
import { lazy, Suspense, useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { Bell, ChevronDown, CircleCheck, CircleUserRound, FolderGit2, History, Maximize2, MessagesSquare,
  Minimize2, PanelBottom, PanelRight, PanelsTopLeft, Search, Settings, SquarePen, SquareTerminal, X } from "lucide-react";
import type { TranscriptItem } from "../../types.js";
import type { DesktopView } from "../Navigation.js";
import type { FileProblems } from "./IdeCode.js";
import type { DesktopLayout } from "./useDesktopLayout.js";
import type { Mod, Pane } from "./preferences.js";
import "./desktop-workbench.css";
import "./agent-pane.css";

const Files = lazy(() => import("./Files.js").then(m => ({ default: m.Files })));
const Terminal = lazy(() => import("./Terminal.js").then(m => ({ default: m.Terminal })));

export interface Studio {
  desktop: DesktopLayout;
  bar: ReactNode;
  projectStart?: ReactNode;
  view: DesktopView;
  title: string;
  status: string;
  unread: number;
  inert: boolean;
  running: boolean;
  waiting: boolean;
  transcript: readonly TranscriptItem[];
  onView: (view: DesktopView) => void;
  onPalette: () => void;
  finder?: import("./Files.js").FileFinder;
  onNew: () => void;
  newDisabled: boolean;
  onAsk: (text: string) => void;
}

interface Props {
  studio: Studio;
  style?: CSSProperties;
  rail: ReactNode;
  tool: Pane | null;
  title: string;
  panels: ReactNode;
  repository: string | null;
  sessionId?: string | null;
  mod: Mod;
  update: (patch: Partial<Mod>) => void;
  onChange: (next: Pane | null) => void;
  children: ReactNode;
}

function Icon({ label, click, children, disabled }: {
  label: string; click: () => void; children: ReactNode; disabled?: boolean;
}) {
  return <button type="button" aria-label={label} title={label} disabled={disabled}
    className="workspace-icon-button" onClick={click}>{children}</button>;
}

function Handle({ name, vertical, value, min, max, change }: {
  name: string; vertical?: boolean; value: number; min: number; max: number; change: (value: number) => void;
}) {
  const adjust = (size: number) => change(Math.round(Math.max(min, Math.min(max, size))));
  return <div role="separator" tabIndex={0} aria-label={name} aria-valuenow={value}
    aria-valuemin={min} aria-valuemax={max} aria-orientation={vertical ? "vertical" : "horizontal"}
    className="ide-handle" onKeyDown={event => {
      if (event.key === (vertical ? "ArrowLeft" : "ArrowUp")) adjust(value + 2);
      else if (event.key === (vertical ? "ArrowRight" : "ArrowDown")) adjust(value - 2);
      else if (event.key === "Home") adjust(min);
      else if (event.key === "End") adjust(max);
      else return;
      event.preventDefault();
    }}
    onPointerDown={event => event.currentTarget.setPointerCapture(event.pointerId)}
    onPointerMove={event => {
      if (!event.currentTarget.hasPointerCapture(event.pointerId)) return;
      const bounds = event.currentTarget.parentElement!.parentElement!.getBoundingClientRect();
      adjust(100 * (vertical ? (bounds.right - event.clientX) / bounds.width : (bounds.bottom - event.clientY) / bounds.height));
    }} />;
}

function useDockSize(key: string, fallback: number, min: number) {
  const [size, setSize] = useState(() => {
    try {
      const raw = Number(localStorage.getItem(key));
      if (raw >= min && raw <= 75) return raw;
    } catch { /* session only */ }
    return fallback;
  });
  useEffect(() => {
    try { localStorage.setItem(key, String(size)); } catch { /* session only */ }
  }, [key, size]);
  useEffect(() => {
    function restore(event: Event) {
      const value = (event as CustomEvent).detail?.[key];
      if (Number.isFinite(value) && value >= min && value <= 75) setSize(value);
    }
    window.addEventListener("cody-layout-sizes", restore);
    return () => window.removeEventListener("cody-layout-sizes", restore);
  }, [key, min]);
  return [size, setSize] as const;
}

function AgentLog({ items, problems, file, go }: {
  items: readonly TranscriptItem[]; problems: boolean; file?: FileProblems; go: (index: number) => void;
}) {
  const rows = items.filter(item => problems
    ? item.type === "failure" || item.tone === "warning" || item.status === "error"
    : item.type === "tool_call" || item.type === "tool_result" || item.type === "system");
  return <div className="ide-log" role="region" aria-label={problems ? "Agent problems" : "Agent output"} tabIndex={0}>
    {problems && file && <section className="ide-file-problems" aria-label="File problems">
      <strong>{file.path}</strong>
      {file.items.map((item, index) => <button type="button" key={index} onClick={() => go(index)}>
        <span data-level={item.severity}>{["", "Error", "Warning", "Info", "Hint"][item.severity]} · {item.line + 1}:{item.character + 1}</span>
        <bdi>{item.message}</bdi>
      </button>)}
    </section>}
    {!rows.length && !(problems && file) && <p>{problems ? "No agent errors or warnings in this chat." : "Tool activity will appear here when the agent runs."}</p>}
    {rows.length > 150 && <p>Showing the latest 150 entries. Open the chat for earlier messages.</p>}
    {rows.slice(-150).map(row => <div key={row.id}>
      <strong>{row.toolLabel ?? row.toolName ?? row.type}</strong>
      {row.status && <span> · {row.status}</span>}
      <pre>{(typeof row.toolResult === "string" ? row.toolResult : row.text).slice(0, 2048)}</pre>
    </div>)}
  </div>;
}

function StatusBar({ studio, repository, onChange, showChat, location }: Pick<Props, "studio" | "repository" | "onChange"> & {
  showChat: boolean; location: string;
}) {
  const { onView, desktop } = studio;
  const { terminal } = desktop;
  const openChat = () => { onView("sessions"); desktop.revealAgent(); };
  return <footer className="ide-status">
    <button type="button" onClick={() => onView("repository")} title={repository ?? "Choose repository"}><FolderGit2 size={14} />
      <bdi>{repository?.split(/[/\\]/).pop() ?? "Repository"}</bdi>
    </button>
    <button type="button" aria-label="Open terminal dock" onClick={() => onChange("terminal")}><SquareTerminal size={14} />
      {terminal === "hidden" ? "Resume terminal" : "Terminal"}</button>
    <button type="button" aria-label="Open Codypendent TUI" title="Codypendent TUI (Ctrl+Shift+`)" onClick={() => onChange("tui")}>
      <PanelsTopLeft size={14} />TUI
    </button>
    {showChat ? <button type="button" onClick={openChat}><MessagesSquare size={14} /> {studio.waiting ? "Needs input" : "Chat"}</button> : null}
    <span className="ide-location">{location}</span>
    <span className="ide-link" data-online={studio.status === "connected"}><CircleCheck size={13} />{studio.status}</span>
    <button type="button" aria-label="Open inbox" onClick={() => onView("inbox")}><Bell size={14} />
      {studio.unread > 0 ? studio.unread : null}</button>
  </footer>;
}

function AgentHeader({ studio, narrow, bottom, update, drag }: Pick<Props, "studio" | "update"> & {
  narrow: boolean; bottom: boolean; drag: (state: boolean) => void;
}) {
  const { onView, desktop: { agent, setAgent } } = studio;
  const toggleAgent = () => setAgent(agent === "chat" ? "split" : "chat");
  const dock = bottom ? "right" : "bottom";
  return <header className="ide-agent-head" draggable={!narrow} title="Drag to dock the agent"
    onDragStart={e => { e.dataTransfer.setData("application/x-codypendent-agent", "agent"); drag(true); }}
    onDragEnd={() => drag(false)}>
    <MessagesSquare size={16} /><strong>Agent</strong>
    {studio.running && <span className="ide-running">{studio.waiting ? "Needs input" : "Running"}</span>}
    <div className="wb-controls">
      <ChatPopOut/>
      <Icon label="Chat history" click={() => onView("library")}><History size={16} /></Icon>
      <Icon label="New chat" disabled={studio.newDisabled} click={studio.onNew}><SquarePen size={16} /></Icon>
      {!narrow && <Icon label={bottom ? "Dock right" : "Dock below"} click={() => update({ dock })}>
        {bottom ? <PanelRight size={16} /> : <PanelBottom size={16} />}
      </Icon>}
      <Icon label={agent === "chat" ? "Restore workspace" : "Expand chat"} click={toggleAgent}>
        {agent === "chat" ? <Minimize2 size={16} /> : <Maximize2 size={16} />}
      </Icon>
    </div>
  </header>;
}

function ToolHeader({ desktop, title, tool, onChange }: Pick<Props, "title" | "tool" | "onChange"> & { desktop: DesktopLayout }) {
  const { agent, setAgent } = desktop;
  return <header className="wb-top">
    <strong>{title}</strong>
    {tool === "tui" && <span>Private</span>}
    <div className="wb-controls">
      {tool !== "browser" && <PopOut panel={tool}/>}
      <Icon label={agent === "tools" ? "Restore panel" : "Expand panel"}
        click={() => setAgent(agent === "tools" ? "split" : "tools")}>
        {agent === "tools" ? <Minimize2 size={15} /> : <Maximize2 size={15} />}
      </Icon>
      {tool === "tui" ? <>
        <Icon label="Hide TUI" click={() => onChange("files")}><ChevronDown size={16} /></Icon>
        <Icon label="End TUI" click={desktop.endTui}><X size={16} /></Icon>
      </> : <Icon label="Close panel" click={() => onChange("files")}><X size={16} /></Icon>}
    </div>
  </header>;
}

function TerminalHeader({ desktop, fileProblems, fullTerminal, toggle, repository }: {
  repository: string | null;
  desktop: DesktopLayout; fileProblems?: FileProblems; fullTerminal: boolean; toggle: () => void;
}) {
  const { consoleTab, setConsoleTab, setTerminal } = desktop;
  return <header>
    <div className="ide-log-choices" role="group" aria-label="Console view">
      {(["Terminal", "Output", "Problems"] as const).map(tab =>
        <button type="button" key={tab} aria-pressed={consoleTab === tab}
          onClick={() => setConsoleTab(tab)}>
          {tab === "Terminal" && <SquareTerminal size={15} />}{tab}
          {tab === "Problems" && fileProblems && <span>{fileProblems.items.length}</span>}
        </button>)}
    </div>
    <div className="wb-controls">
      <Icon label={fullTerminal ? "Restore terminal" : "Expand terminal"} click={toggle}>
        {fullTerminal ? <Minimize2 size={15} /> : <Maximize2 size={15} />}
      </Icon>
      <Icon label="Hide terminal" click={() => setTerminal("hidden")}><ChevronDown size={16} /></Icon>
      <Icon label="Close terminal and end shell" click={() => { closeShells(repository); setTerminal("closed"); }}><X size={16} /></Icon>
    </div>
  </header>;
}

function useAgentDock(mod: Mod, update: Props["update"], narrow: boolean) {
  const [stackSize, setStackSize] = useDockSize("codypendent.desktop.narrowHeight", 50, 25);
  const [width, setWidth] = useDockSize("codypendent.desktop.agentWidth", 26, 25);
  const bottom = narrow || mod.dock === "bottom";
  const agentSize = narrow ? stackSize : bottom ? mod.height : width;
  function resizeAgent(value: number) {
    if (narrow) setStackSize(value);
    else if (bottom) update({ height: value });
    else setWidth(value);
  }
  return { bottom, agentSize, resizeAgent };
}

function visibility({ view, desktop: { agent, terminal, zen } }: Studio, tool: Pane | null, expanded: boolean) {
  const session = view === "sessions";
  if (zen && session && !tool) {
    return { session, split: false, showTools: true, showAgent: false, showTerminal: false, fullTerminal: false, files: true };
  }
  const split = session && agent === "split";
  const showTools = session && agent !== "chat";
  const showAgent = !session || agent !== "tools";
  const showTerminal = terminal === "open" && showTools;
  const fullTerminal = showTerminal && expanded;
  const files = showTools && !tool && !fullTerminal;
  return { session, split, showTools, showAgent, showTerminal, fullTerminal, files };
}

function EditorBar({ studio, focused }: { studio: Studio; focused:boolean }) {
  if (!focused) return studio.bar;
  return <header className="ide-zen">
      <button onClick={studio.onPalette} type="button"><Search size={14} /> Commands</button>
      <button type="button" onClick={studio.desktop.toggleZen}><Minimize2 size={14} /> Exit Zen mode</button>
    </header>;
}

export function DesktopWorkbench({ studio, style, rail, tool, title, panels, repository, sessionId, mod, update, onChange, children }: Props) {
  const { desktop, onView } = studio;
  const { consoleTab, setConsoleTab, setTerminal, terminal, explorer, setExplorer } = desktop;
  const [fileProblems, setFileProblems] = useState<FileProblems>();
  const [location, setLocation] = useState("");
  const [height, setHeight] = useDockSize("codypendent.desktop.terminalHeight", 31, 18);
  const [expanded, expand] = useState(false);
  const [dragging, drag] = useState(false);
  const [narrow, setNarrow] = useState(false);
  const stage = useRef<HTMLDivElement>(null);
  const { bottom, agentSize, resizeAgent } = useAgentDock(mod, update, narrow);
  const { session, split, showTools, showAgent, showTerminal, fullTerminal, files } = visibility(studio, tool, expanded);

  useLayoutEffect(() => {
    if (!stage.current || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(([entry]) => setNarrow(entry.contentRect.width < 760));
    observer.observe(stage.current);
    return () => observer.disconnect();
  }, []);
  useLayoutEffect(() => {
    expand(false);
  }, [showTerminal, tool, studio.finder?.query]);
  useLayoutEffect(() => {
    if (terminal !== "open") return;
    const restore = () => expand(false);
    window.addEventListener("cody-editor-blocked", restore);
    return () => window.removeEventListener("cody-editor-blocked", restore);
  }, [terminal]);
  useLayoutEffect(() => setLocation(""), [repository]);

  const focused = !!desktop.zen && files;
  const tree = !focused && explorer;
  const showTree = files && tree && !!repository;
  const toggleFiles = () => {
    if (focused) { desktop.setZen(false); setExplorer(true); }
    else setExplorer(shown => !shown);
  };
  return <div className="wb-root ide-root" data-cat={cats.some(name => name === mod.accent)} inert={studio.inert} data-accent={mod.accent}
    data-compact={mod.compact} data-mono={mod.mono} style={style}>
    <EditorBar studio={studio} focused={focused}/>
    <div className="ide-area">
      <div className="ide-rail" hidden={focused}>
        {rail}
        <Icon label="Find command" click={studio.onPalette}><Search size={20} /></Icon>
        <div className="ide-rail-base">
          <Icon label="Show conversations" click={desktop.toggleNavigation}><CircleUserRound size={20} /></Icon>
          <Icon label="Model settings" click={() => onView("models")}><Settings size={20} /></Icon>
        </div>
      </div>
      <div ref={stage} className="ide-stage" data-bottom={bottom} data-split={split}
        style={{ "--ide-agent-size": agentSize + "%" } as CSSProperties}>
        {dragging && <AgentDrop update={update} finish={() => drag(false)}/>}
        <div className="ide-centre" hidden={!showTools} data-tree={showTree} data-terminal={showTerminal}
          style={{ "--ide-terminal-height": fullTerminal ? "100%" : height + "%" } as CSSProperties}>
          {showTree && <ExplorerHandle />}
          <aside className="ide-doc" aria-label="Files panel" hidden={!files}>
            <Suspense fallback={<span className="workspace-loading">Opening files…</span>}>
              {repository ? <Files finder={studio.finder} active={files} repository={repository} ide={{
                onProblems: setFileProblems, showProblems: () => { desktop.setZen(false); setConsoleTab("Problems"); setTerminal("open"); },
                explorer: tree, onToggleExplorer: toggleFiles, onAsk: studio.onAsk, onLocation: setLocation,
                transcript: studio.transcript, sessionId,
                onNewChat: studio.onNew, newChatDisabled: studio.newDisabled,
              }} /> : <section className="ide-start">
                {studio.projectStart ?? <div className="project-welcome">
                  <h2>Open a workspace</h2>
                  <div className="welcome-actions">
                    <button type="button" aria-label="Open repository settings" onClick={() => onView("repository")}>Choose repository</button>
                  </div>
                </div>}
              </section>}
            </Suspense>
          </aside>
          <aside className="ide-other" hidden={!tool || fullTerminal} aria-label={title + " panel"}>
            <ToolHeader desktop={desktop} title={title} tool={tool} onChange={onChange} />
            {panels}
          </aside>
          <aside className="ide-terminal" aria-label="Terminal panel" hidden={!showTerminal} data-expanded={fullTerminal}>
            {!fullTerminal && <Handle name="Resize terminal" min={18} max={75} value={height} change={setHeight} />}
            <TerminalHeader repository={repository} desktop={desktop} fileProblems={fileProblems} fullTerminal={fullTerminal}
              toggle={() => expand(!expanded)} />
            {terminal !== "closed" && <Suspense fallback={null}>
              <Terminal persist active={showTerminal && consoleTab === "Terminal"} sessionId={sessionId} repository={repository} />
            </Suspense>}
            {showTerminal && consoleTab !== "Terminal" &&
              <AgentLog items={studio.transcript} problems={consoleTab === "Problems"} file={fileProblems}
                go={index => {
                  expand(false);
                  if (!files) onChange("files");
                  if (stage.current && stage.current.clientWidth < 760) setExplorer(false);
                  requestAnimationFrame(() => fileProblems?.reveal(fileProblems.items[index]));
                }} />}
          </aside>
        </div>
        <AgentArea studio={studio} update={update} session={session} split={split} showAgent={showAgent}
          agentSize={agentSize} bottom={bottom} resizeAgent={resizeAgent} drag={drag} narrow={narrow}>
          {children}
        </AgentArea>
      </div>
    </div>
    {!focused && <StatusBar studio={studio} repository={repository} onChange={onChange}
      showChat={!showAgent || !session} location={files ? location : ""} />}
  </div>;
}

function AgentArea({studio,update,session,split,showAgent,agentSize,bottom,resizeAgent,drag,narrow,children}:
  Pick<Props,"studio"|"update"|"children"> & {
    session:boolean; split:boolean; showAgent:boolean; agentSize:number; bottom:boolean; narrow:boolean;
    drag:(next:boolean)=>void; resizeAgent:(next:number)=>void;
  }) {
  const {desktop} = studio;
  return <div className={session ? "ide-agent chat-surface" : "ide-page"} hidden={!showAgent}>
          {split && <Handle name="Resize agent" value={agentSize} vertical={!bottom} min={25} max={75}
            change={resizeAgent} />}
          {session && <AgentHeader drag={drag} studio={studio} narrow={narrow} bottom={bottom} update={update} />}
          {session && <button className="ide-session" type="button" title="Browse conversations" onClick={desktop.toggleNavigation}>
            <span>{studio.title}</span><ChevronDown size={14} />
          </button>}
          {children}
        </div>;
}
