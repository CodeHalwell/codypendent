import { FileSessions } from "./FileSessions.js";
import { lazy, Suspense, useEffect, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { toolDrag } from "./Layouts.js";
import { canCloseWorkbench } from "./editorGuard.js";
import { PopOut } from "./PanelWindows.js";
import { closeShells } from "./shellPool.js";
import { openFile } from "./openFile.js";
import { Play, Container, Package, DatabaseIcon, Send, Store, Keyboard, Bug, FlaskConical, FolderSearch, Pin, Download, Files as Folder, GitCompareArrows, Globe, PanelsTopLeft, Maximize2, Minimize2, PanelBottom, PanelRight, Network, SlidersHorizontal, SquareTerminal, X } from "lucide-react";
import { useExtensions } from "./extensionLibrary.js";
import { ExtensionPanel } from "./Extensions.js";
import { cats, extra, tools, useMod, type Pane, type Builtin, type Tool as ToolName } from "./preferences.js";
import "./workbench.css";
import { DesktopWorkbench, type Studio } from "./DesktopWorkbench.js";

const Agents = lazy(() => import("./Agents.js").then(m => ({ default: m.Agents })));
const Files = lazy(() => import("./Files.js").then(m => ({ default: m.Files })));
const Changes = lazy(() => import("./Changes.js").then(m => ({ default: m.Changes })));
const Terminal = lazy(() => import("./Terminal.js").then(m => ({ default: m.Terminal })));
const Browser = lazy(() => import("./Browser.js").then(m => ({ default: m.Browser })));
const Mods = lazy(() => import("./Mods.js").then(m => ({ default: m.Mods })));

const Debugger = lazy(() => import("./Debugger.js").then(m => ({ default: m.Debugger })));
const TestExplorer = lazy(() => import("./TestExplorer.js").then(m => ({ default: m.TestExplorer })));
const ProjectSearch = lazy(() => import("./ProjectSearch.js").then(m => ({ default: m.ProjectSearch })));
const Updates = lazy(() => import("./Updates.js").then(m => ({ default: m.Updates })));

const RunTasks = lazy(() => import("./RunTasks.js").then(m => ({ default: m.RunTasks })));
const Environments = lazy(() => import("./Environments.js").then(m => ({ default: m.Environments })));
const Dependencies = lazy(() => import("./Dependencies.js").then(m => ({ default: m.Dependencies })));
const Database = lazy(() => import("./Database.js").then(m => ({ default: m.Database })));
const RestClient = lazy(() => import("./RestClient.js").then(m => ({ default: m.RestClient })));
const Marketplace = lazy(() => import("./Marketplace.js").then(m => ({ default: m.Marketplace })));
const Keymap = lazy(() => import("./Keymap.js").then(m => ({ default: m.Keymap })));
const icons = { tasks: Play, environments: Container, dependencies: Package, database: DatabaseIcon, rest: Send, market: Store, keymap: Keyboard, search: FolderSearch, debug: Bug, tests: FlaskConical, pins: Pin, updates: Download, files: Folder, changes: GitCompareArrows, terminal: SquareTerminal, tui: PanelsTopLeft, browser: Globe, agents: Network, mods: SlidersHorizontal };
const titles = { ...extra, files: "Files", changes: "Changes", terminal: "Terminal", tui: "Codypendent TUI", browser: "Browser", agents: "Agents", mods: "Mods" };
export const panes: Builtin[] = [...tools, "mods"];
const shortcuts: Partial<Record<Builtin, string>> = { search: "⌘⇧F / Ctrl+Shift+F", terminal: "Ctrl+`", tui: "Ctrl+Shift+`" };
const descriptions: Partial<Record<Builtin,string>> = {
  environments: "SSH terminals, Docker containers and Kubernetes workloads",
  rest: "OpenAPI, GraphQL and REST request collections",
  database: "SQLite console and local database catalogues",
};
export const paneCommands = panes.map(tool => ({
  id: "pane:" + tool, title: titles[tool], description: descriptions[tool] ?? "Open " + titles[tool] + " beside chat",
  key: shortcuts[tool] ?? "—", group: "Workspace",
}));

interface Props {
  studio?: Studio;
  chatBar?: ReactNode;
  viewKey?: string;
  chatInert?: boolean;
  conversation?: boolean;
  children: ReactNode;
  sessionId?: string | null;
  onOpenSession?: (sessionId: string) => void;
  onCommand?: (slash: string) => void;
  pane: Pane | null;
  onChange: (pane: Pane | null) => void;
  onInspect: (url: string) => void;
  onAsk?: (text: string) => void;
  contextPanel?: ReactNode;
  running?: boolean;
  runId?: string | null;
  onPlugins: () => void;
  repository: string | null;
}

function Divider({ bottom, size, onResize }: { bottom: boolean; size: number; onResize: (value: number) => void }) {
  const resize = (size: number) => onResize(Math.max(25, Math.min(75, Math.round(size))));
  return <div role="separator" tabIndex={0} aria-label="Resize panel" className="wb-divider"
    aria-orientation={bottom ? "horizontal" : "vertical"} aria-valuenow={size} aria-valuemin={25} aria-valuemax={75}
    onKeyDown={e => {
      if (e.key === (bottom ? "ArrowUp" : "ArrowLeft")) resize(size + 2);
      else if (e.key === (bottom ? "ArrowDown" : "ArrowRight")) resize(size - 2);
      else return;
      e.preventDefault();
    }}
    onPointerDown={e => e.currentTarget.setPointerCapture(e.pointerId)}
    onPointerMove={e => {
      if (!e.currentTarget.hasPointerCapture(e.pointerId)) return;
      const box = e.currentTarget.parentElement!.getBoundingClientRect();
      resize(100 * (bottom ? (box.bottom - e.clientY) / box.height : (box.right - e.clientX) / box.width));
    }} />;
}

type PanelProps = Pick<Props, "pane" | "onInspect" | "repository" | "sessionId" | "onOpenSession"
  | "onAsk" | "contextPanel" | "running" | "runId" | "onChange"> & { tui?: boolean };

function Tool({ tool, options }: { tool: typeof tools[number]; options: PanelProps }) {
  const { pane, repository, onAsk, onChange, sessionId, onOpenSession, onInspect, contextPanel, running, runId } = options;
  const active = pane === tool;
  const onOpenFile = (path: string, line: number) => {
    if (!repository) return;
    onChange("files");
    openFile(repository, path, line);
  };
  const props = { active, repository, onAsk, onOpenFile };
  switch (tool) {
    case "tasks": return <RunTasks {...props} />;
    case "environments": return <Environments {...props} />;
    case "dependencies": return <Dependencies {...props} />;
    case "database": return <Database {...props} />;
    case "rest": return <RestClient {...props} />;
    case "market": return <Marketplace {...props} />;
    case "keymap": return <Keymap {...props} />;
    case "pins": return contextPanel;
    case "updates": return <Updates running={!!running} />;
    case "search": return <ProjectSearch {...props} />;
    case "tests": return <TestExplorer {...props} onAgents={() => onChange("agents")} />;
    case "debug": return <Debugger {...props} />;
    case "terminal": return <Terminal {...props} persist sessionId={sessionId} />;
    case "tui": return <Terminal {...props} program="tui" sessionId={sessionId} onOpenSession={onOpenSession} />;
    case "agents": return <Agents {...props} onOpenSession={onOpenSession} />;
    case "browser": return <Browser {...props} sessionId={sessionId} onInspect={onInspect} running={running} runId={runId} />;
    case "changes": return <Changes {...props} />;
    case "files": return <Files {...props} />;
  }
}

function Panels(options: PanelProps) {
  const { pane, tui } = options;
  const [visited, setVisited] = useState(() => new Set<Pane>());
  useEffect(() => {
    if (pane && !visited.has(pane)) setVisited(previous => new Set(previous).add(pane));
  }, [pane, visited]);
  return tools.map(tool => {
    if (tool === "tui" && tui === false) return null;
    if (!visited.has(tool) && pane !== tool) return null;
    return <div key={tool} className="wb-body" hidden={pane !== tool}>
      <Suspense fallback={<p className="workspace-loading">Opening {titles[tool]}…</p>}>
        <Tool tool={tool} options={options} />
      </Suspense>
    </div>;
  });
}

function useLastTool(pane: Pane | null) {
  const previous = useRef<ToolName>("files");
  useEffect(() => {
    if (!pane || pane === "terminal" || pane === "tui") previous.current = "files";
    else if (tools.some(tool => tool === pane)) previous.current = pane as ToolName;
  }, [pane]);
  return previous;
}

function useWorkbenchExtensions(pane: Pane | null, onChange: Props["onChange"]) {
  const library = useExtensions();
  const enabled = library.installed.filter(x => x.enabled).map(x => x.extension);
  const extensions = enabled.filter(x => x.panel);
  const selected = extensions.find(m => pane === "mod:" + m.id);
  const theme = enabled.find(x => x.id === library.theme)?.theme;
  const title = selected?.panel?.title ?? titles[pane as Builtin] ?? "Mods";
  const colours = theme ? {
    "--cody-accent": `light-dark(${theme.light}, ${theme.dark})`,
    "--cody-link": "var(--cody-accent)",
    ...(theme.canvas ? {
      "--cody-canvas": `light-dark(${theme.canvas[0]}, ${theme.canvas[1]})`,
      "--ide-editor": `light-dark(${theme.canvas[0]}, ${theme.canvas[1]})`,
    } : {}),
  } as CSSProperties : undefined;
  useEffect(() => {
    if (pane?.startsWith("mod:") && !selected) onChange("mods");
  }, [pane, selected, onChange]);
  return { extensions, selected, title, colours };
}

type RailProps = Pick<Props, "studio" | "pane" | "onChange"> & ReturnType<typeof useMod> & {
  extensions: ReturnType<typeof useWorkbenchExtensions>["extensions"];
};
function Rail({ studio, pane, onChange, mod, update, extensions }: RailProps) {
  const bar: Builtin[] = [...mod.pinned, "mods"];
  function pressed(name: Builtin) {
    if (studio && name === "terminal") return studio.desktop.terminal === "open";
    if (studio && name === "files") return (!pane || pane === name) && studio.desktop.explorer;
    return pane === name;
  }
  const fallback = studio ? "files" : null;
  const showingTools = studio?.view === "sessions" && studio.desktop.agent !== "chat";
  function toggle(name: Builtin) {
    if (showingTools && studio) {
      if (name === "terminal" && pressed(name)) return studio.desktop.setTerminal("hidden");
      if (name === "files" && (!pane || pane === name)) return studio.desktop.setExplorer(v => !v);
    }
    onChange(pane === name ? fallback : name);
  }
  return (
    <div role="group" aria-label="Workspace tools" className="wb-rail">
      {bar.map(name => {
        const Icon = icons[name];
        return <button type="button" key={name} {...toolDrag(name, mod, update)} aria-label={titles[name]} aria-pressed={pressed(name)}
          className="workspace-icon-button" data-tool={name} title={titles[name] + (shortcuts[name] ? " (" + shortcuts[name] + ")" : "")}
          onClick={() => toggle(name)}><Icon size={studio ? 20 : 17} /></button>;
      })}
      {extensions.map(ext => <button key={ext.id} type="button" data-extension={ext.id}
        title={ext.panel!.title} aria-label={ext.panel!.title} className="workspace-icon-button"
        aria-pressed={pane === "mod:" + ext.id} onClick={() => onChange(pane === "mod:" + ext.id ? (studio ? "files" : null) : `mod:${ext.id}`)}>
        {ext.panel!.title.slice(0, 2)}</button>)}
    </div>
  );
}

function toolVisibility(studio: Studio | undefined, pane: Pane | null) {
  const tool = studio && (pane === "files" || pane === "terminal") ? null : pane;
  return { tool, active: !studio || (studio.view === "sessions" && studio.desktop.agent !== "chat") };
}

function ClosePanel({ pane, repository, onChange }: Pick<Props, "pane" | "repository" | "onChange">) {
  const close = () => {
    if (!canCloseWorkbench()) return;
    if (pane === "terminal") closeShells(repository);
    onChange(null);
  };
  return <button className="workspace-icon-button" type="button" aria-label="Close panel"
    title={pane === "terminal" ? "Close terminal and end shells" : "Close panel"} onClick={close}>
    <X size={16} />
  </button>;
}

function useClassicPanel(pane: Pane | null, mod: RailProps["mod"], enabled: boolean, viewKey?: string, sessionId?: string | null) {
  const [zoom, setZoom] = useState(false);
  const stage = useRef<HTMLDivElement>(null);
  const [narrow, setNarrow] = useState(false);
  const bottom = mod.dock === "bottom" || narrow;
  useEffect(() => {
    if (!enabled || !stage.current || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(([entry]) => setNarrow(entry.contentRect.width < 780));
    observer.observe(stage.current);
    return () => observer.disconnect();
  }, [enabled]);
  useEffect(() => { if (!pane) setZoom(false); }, [pane]);
  useEffect(() => { setZoom(false); }, [enabled, viewKey, sessionId]);
  const size = bottom ? mod.height : mod.width;
  return { zoom, setZoom, stage, narrow, bottom, size, maximize: zoom && !!pane };
}

export function Workbench(props: Props) {
  return <FileSessions><WorkbenchLayout {...props} /></FileSessions>;
}

function WorkbenchLayout({ studio, chatBar, viewKey, chatInert, conversation, children, pane, onChange, repository, onPlugins, onInspect, sessionId, onOpenSession, onCommand, ...extras }: Props) {
  const { mod, update } = useMod();
  const previous = useLastTool(pane);
  const { zoom, setZoom, stage, narrow, bottom, size, maximize } = useClassicPanel(pane, mod, !studio, viewKey, sessionId);
  const dockLabel = bottom ? "Dock right" : "Dock below";
  const zoomLabel = zoom ? "Restore panel" : "Expand panel";
  const { extensions, selected, title, colours } = useWorkbenchExtensions(pane, onChange);
  const rail = <Rail {...{ studio, pane, onChange, mod, update, extensions }}/>;
  const { tool, active } = toolVisibility(studio, pane);
  const panels = <>
    <Panels {...extras} onChange={onChange} key={repository} tui={studio?.desktop.tui} sessionId={sessionId} onOpenSession={onOpenSession} pane={active ? tool : null} onInspect={onInspect} repository={repository} />
    {selected && <ExtensionPanel key={JSON.stringify([repository, selected])} mod={selected} repository={repository} run={slash => onCommand?.(slash)} />}
    {pane === "mods" && <Suspense fallback={null}><Mods mod={mod} update={update} onPlugins={onPlugins} previous={previous.current} open={onChange} desktop={studio?.desktop}/></Suspense>}
  </>;
  if (studio) return <DesktopWorkbench studio={studio} style={colours} rail={rail}
    tool={tool} title={title} panels={panels} repository={repository} sessionId={sessionId}
    mod={mod} update={update} onChange={onChange}>
    {children}
  </DesktopWorkbench>;
  return <div className="wb-root chat-root" inert={chatInert} style={colours} data-cat={cats.some(name => name === mod.accent)} data-accent={mod.accent} data-compact={mod.compact} data-mono={mod.mono}>
    {chatBar}
    <div className="chat-area">
      <div ref={stage} className={conversation ? "wb-stage chat-surface" : "wb-stage"} data-bottom={bottom} data-zoom={maximize}
        style={{ "--wb-size": size + "%" } as CSSProperties}>
        {children}
        {pane && !zoom && <Divider bottom={bottom} size={size}
          onResize={value => update(bottom ? { height: value } : { width: value })} />}
        {pane && <aside className="wb-pane" aria-label={title + " panel"}>
          <header className="wb-top">
            <strong>{title}</strong>
            {repository && <span title={repository}>{repository.split(/[\\/]/).pop()}</span>}
            <div className="wb-controls">
              {pane !== "browser" && <PopOut panel={pane}/>}
              {!narrow && <button className="workspace-icon-button" type="button" aria-label={dockLabel}
                title={dockLabel} onClick={() => { update({ dock: bottom ? "right" : "bottom" }); setZoom(false); }}>
                {bottom ? <PanelRight size={15} /> : <PanelBottom size={15} />}</button>}
              <button className="workspace-icon-button" type="button" aria-label={zoomLabel}
                title={zoomLabel} onClick={() => setZoom(!zoom)}>
                {zoom ? <Minimize2 size={15} /> : <Maximize2 size={15} />}</button>
              <ClosePanel pane={pane} repository={repository} onChange={onChange}/>
            </div>
          </header>
          {panels}
        </aside>}
      </div>
      {rail}
    </div>
  </div>;
}
