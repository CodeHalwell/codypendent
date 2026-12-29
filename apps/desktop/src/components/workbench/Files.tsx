import { AddFolder, FolderList, useFolders } from "./WorkspaceFolders.js";
import { useDiscoveryBuffers } from "./discoveryBuffers.js";
import { CodeFile } from "./CodeFile.js";
import { lineEndings, useBuffers } from "./useBuffers.js";
import { useRecovery, RecoveryNotice } from "./useRecovery.js";
import { useLocations, SaveTabs, SaveFailures, moveTab, tabDrag } from "./editorNavigation.js";
import { useBookmarks } from "./Bookmarks.js";
import { QuickOpen } from "./QuickOpen.js";
import { useFileSessions, useTabsSession, useStoreTabs } from "./FileSessions.js";
import { DividerContext, EditorDivider, useSplitEditor } from "./SplitEditor.js";
import { useFileRefresh, useProjectEdits } from "./language/useProjectEdits.js";
import { useEditorPreferences } from "./useEditorPreferences.js";
import { useOpenFile } from "./openFile.js";
import type { EditorControl } from "./editorControl.js";
import { useLayoutEffect, useMemo, useRef, useState } from "react";
import { FileGlyph, FolderGlyph } from "./FileIcon.js";
import { ServerMenu } from "./language/ServerMenu.js";
import { useLanguage } from "./language/useLanguage.js";
import type { Target } from "./language/client.js";
import { jumpToLine, type IDEOptions } from "./IdeCode.js";
import { invoke } from "@tauri-apps/api/core";
import { canCloseWorkbench, guardEditor } from "./editorGuard.js";
import { requirePageKey } from "./pageKey.js";
import { ArrowLeft, ChevronDown, ChevronRight, FolderTree, MessageSquarePlus, PanelLeft, Search, X } from "lucide-react";
import { Message, Name, Refresh, Source, useWorkspace, type Preview, type RequestContext, type WorkspaceProps } from "./workspace.js";

interface Entry { name: string; directory: boolean }
interface Listing { entries: Entry[]; truncated: boolean }
interface BranchProps {
  marks?: Map<string, string>;
  context: RequestContext;
  path: string;
  selected: string | null;
  select: (path: string) => void;
}

function Directory({ entry, ...branch }: BranchProps & { entry: Entry }) {
  const [expanded, setExpanded] = useState(false);
  const Chevron = expanded ? ChevronDown : ChevronRight;
  return <li>
    <button type="button" className="wb-row" aria-expanded={expanded} onClick={() => setExpanded(!expanded)}>
      <Chevron size={13} aria-hidden /><FolderGlyph path={branch.path} expanded={expanded} />
      <bdi title={branch.path}>{entry.name}</bdi>
    </button>
    {expanded && <Branch {...branch} />}
  </li>;
}

function Branch(props: BranchProps) {
  const { context, path, selected, select } = props;
  const { data, error } = useWorkspace<Listing>(context, "workspace_list_files", path);
  if (error) return <Message error>{error}</Message>;
  if (!data) return <Message>Loading files…</Message>;
  if (!data.entries.length) return <Message>Empty folder</Message>;
  return <>
    <ul className="wb-tree">
      {data.entries.map((entry) => {
        const file = path ? path + "/" + entry.name : entry.name;
        return entry.directory
          ? <Directory key={file} {...props} path={file} entry={entry} />
          : <li key={file}>
              <button className="wb-row wb-leaf" type="button" aria-current={selected === file || undefined} onClick={() => select(file)}>
                <FileGlyph path={file} /><bdi title={file}>{entry.name}</bdi>
                {props.marks?.has(file) && <span className="wb-status" aria-hidden data-kind={props.marks.get(file)}>
                  {props.marks.get(file)}
                </span>}
              </button>
            </li>;
      })}
    </ul>
    {data.truncated && <Message>Only the first {data.entries.length} entries are shown.</Message>}
  </>;
}

interface EditorProps {
  repository: string;
  path: string;
  expected: string;
  finish: (text?: string) => void;
}

function Editor({ repository, path, expected, finish }: EditorProps) {
  const [draft, setDraft] = useState(expected);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");
  const [discard, setDiscard] = useState(false);
  const dirty = draft !== expected;
  useDiscoveryBuffers(repository, useMemo(() => dirty ? [{ path, text: draft }] : [], [dirty, draft, path]));
  useLayoutEffect(() => {
    if (!dirty) return;
    return guardEditor(() => setDiscard(true));
  }, [dirty]);
  const save = async () => {
    if (!dirty || saving) return;
    setError("");
    setSaving(true);
    try {
      await invoke("workspace_save_file", { pageKey: requirePageKey(), repository, path, expected, text: draft });
      finish(draft);
    } catch (reason) {
      setError(String(reason));
      setSaving(false);
    }
  };
  const change = (value: string) => {
    setDiscard(false);
    setDraft(lineEndings(expected, value));
  };
  const actions = <div className="wb-actions-row">
      {discard && !saving ? <>
        <span>Discard unsaved edits?</span>
        <button type="button" onClick={() => setDiscard(false)}>Keep editing</button>
        <button type="button" className="wb-discard" onClick={() => finish()}>Discard</button>
      </> : <>
        <span>{dirty ? "Unsaved edits" : "Editing"}</span>
        <button type="button" disabled={saving} onClick={() => dirty ? setDiscard(true) : finish()}>Cancel</button>
        <button type="button" disabled={!dirty || saving} onClick={save}>{saving ? "Saving…" : "Save"}</button>
      </>}
    </div>;
  return <div className="wb-editor">
    {error && <Message error>{error}</Message>}
    {actions}<textarea autoFocus aria-label={"Edit " + path} spellCheck={false} wrap="off" readOnly={saving}
      value={draft} onChange={event => change(event.target.value)}
      onKeyDown={event => {
        event.stopPropagation();
        if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "s") {
          event.preventDefault();
          void save();
        }
      }} />
  </div>;
}

function Viewer({ context, path, line }: { context: RequestContext; path: string; line?: number }) {
  const { data, error } = useWorkspace<Preview>(context, "workspace_read_file", path);
  const [editing, setEditing] = useState<{ expected: string }>();
  const [saved, setSaved] = useState<{ previous?: Preview; text: string }>();
  if (editing !== undefined) return <Editor path={path} repository={context.repository} {...editing}
    finish={text => {
      if (text !== undefined) setSaved({ previous: data, text });
      setEditing(undefined);
    }} />;
  if (error) return <Message error>{error}</Message>;
  if (!data) return <Message>Opening file…</Message>;
  const preview = saved?.previous === data ? { text: saved.text, truncated: false } : data;
  return <div className="wb-editor">
    {!preview.truncated && <div className="wb-actions-row">
      <span>{saved?.previous === data ? "Saved" : "Preview"}</span>
      <button type="button" onClick={() => setEditing({ expected: preview.text })}>Edit file</button>
    </div>}
    <div className="wb-scroll" role="region" aria-label={"Read-only preview of " + path} tabIndex={0}>
      <Source preview={preview} line={line} />
    </div>
  </div>;
}

function Explorer({ repository, active, folders }: ExplorerProps) {
  const { revision, refresh } = useFileRefresh(repository);
  const previews = useFileSessions()?.previews;
  const [path, setPath] = useState(() => previews?.get(repository)?.path ?? null);
  const [line, setLine] = useState(() => previews?.get(repository)?.line);
  useLayoutEffect(() => {
    if (path) previews?.set(repository, { path, line });
    else previews?.delete(repository);
  }, [previews, repository, path, line]);
  const select = (next: string | null, target?: number) => {
    if (next !== path && !canCloseWorkbench()) return;
    setPath(next);
    setLine(target);
  };
  useOpenFile(repository, active, point => select(point.path, point.line));
  const context = { repository, active, revision };
  const root = repository.split(/[/\\]/).at(-1);
  return <div className={"wb-files" + (path ? " has-file" : "")}>
    <div className="wb-bar">
      {path ? <>
        <button className="wb-icon" type="button" aria-label="Back to files" title="Back to files" onClick={() => select(null)}>
          <ArrowLeft size={15} aria-hidden />
        </button>
        <FileGlyph path={path} /><Name path={path} />
      </> : <>
        <FolderTree size={15} aria-hidden />
        <span className="wb-title" title={repository}>{root}</span>
      </>}
      <AddFolder folders={folders} />
      <Refresh label="Refresh files" onClick={refresh} />
    </div>
    <div className="wb-split">
      <nav aria-label="Repository files" className="wb-browser wb-scroll">
        <FolderList folders={folders} />
        <Branch path="" context={context} selected={path} select={select} />
      </nav>
      {path && <Viewer key={path} path={path} context={context} line={line} />}
    </div>
  </div>;
}

export interface FileFinder {
  query: string | null;
  setQuery: (query: string | null) => void;
  onCommands: () => void;
}

interface ExplorerProps { repository: string; active: boolean; folders: ReturnType<typeof useFolders> }
type FilesProps = WorkspaceProps & { ide?: IDEOptions; finder?: FileFinder };

export function Files({ repository, ...props }: FilesProps) {
  if (!repository) return <section className="wb-workspace" aria-label="Files"><Message>Choose a repository to browse files.</Message></section>;
  return <Workspace key={repository} primary={repository} {...props} />;
}

function Workspace({ primary, active, ide, finder }: Omit<FilesProps, "repository"> & { primary: string }) {
  const folders = useFolders(primary, active);
  const props = { repository: folders.selected, active, folders };
  return <section className={ide ? "wb-workspace ide-workspace" : "wb-workspace"} aria-label="Files">
    {ide ? <IdeExplorer key={folders.selected} {...props} ide={ide} finder={finder} />
      : <Explorer key={folders.selected} {...props} />}
  </section>;
}

const emptyProblems: never[] = [];

function initialFiles(saved?: { path: string | null; tabs: string[]; recent: string[] }) {
  return saved ?? { path: null, tabs: [], recent: [] };
}

function IdeExplorer({ repository, active, ide, finder, folders }: ExplorerProps & { ide: IDEOptions; finder?: FileFinder }) {
  const { revision, refresh } = useFileRefresh(repository);
  const dirtyPaths = useRef<ReadonlySet<string>>(new Set());
  const edits = useProjectEdits(repository, dirtyPaths);
  const [expanded, setExpanded] = useState(true);
  const session = useTabsSession(repository);
  const { saved } = session;
  const [initial] = useState(() => initialFiles(saved));
  const [path, setPath] = useState(initial.path);
  const [tabs, setTabs] = useState(initial.tabs);
  const [recent, setRecent] = useState(initial.recent);
  const settings = useEditorPreferences(tabs, path, saved);
  const { pinned, options: { split } } = settings;
  useStoreTabs(session, { tabs, path, recent, split, pinned });
  const pair = useSplitEditor({ session, settings, path, tabs, select });
  const peer = useRef<EditorControl>(null);
  const language = useLanguage(repository, path, repository === folders.primary);
  const text = language.doc?.value ?? "";
  const destination = useRef<Target | null>(null);
  const input = useRef<EditorControl>(null);
  const files = useBuffers(repository, path, select, !!settings.options.autosave && !edits.busy);
  dirtyPaths.current = new Set(files.dirty.map(item => item.path));
  const recovery = useRecovery(repository, files.dirty, drafts => {
    files.restore(drafts);
    setTabs(current => [...new Set([...current, ...drafts.map(item => item.path)])]);
    setPath(current => current ?? drafts[0].path);
  });
  const locations = useLocations(path, input, jump);
  const restoreLocation = useRef(false);
  const host = useRef<HTMLDivElement>(null);
  const currentTab = useRef<HTMLButtonElement>(null);
  const context = { repository, active, revision };
  const { data: changes } = useWorkspace<Array<{ path: string; status: string }>>({ ...context, active: active && repository === folders.primary }, "workspace_changes");
  const marks = useMemo(() => new Map(changes?.map(change => [change.path, change.status])), [changes]);
  const root = repository.split(/[/\\]/).at(-1);
  const outline = useMemo(() => {
    if (language.symbols.length) return language.symbols.map(item => ({ ...item, name: item.name || item.path }));
    const symbols: { name: string; line: number; character?: number }[] = [];
    for (const [line, value] of text.split("\n").entries()) {
      const match = /^\s*(?:(?:export|default|pub|async|abstract)\s+)*(?:(?:class|interface|type|enum|function|fn|def|struct|const)\s+([\w$]+)|#{1,6}\s+(.+))/.exec(value);
      if (match) symbols.push({ name: match[1] ?? match[2], line });
      if (symbols.length >= 200) break;
    }
    return symbols;
  }, [text, language.symbols]);
  useLayoutEffect(() => {
    if (!language.doc || !input.current || language.doc.path !== path) return;
    if (restoreLocation.current) {
      restoreLocation.current = false;
      locations.restore();
    }
    if (!destination.current || destination.current.path !== path) return;
    jumpToLine(input.current, destination.current.line, destination.current.character);
    destination.current = null;
  }, [language.doc, path]);
  useLayoutEffect(() => {
    if (!path || !language.problems.length) return;
    ide.onProblems?.({ path, items: language.problems, reveal: item => {
      if (input.current) jumpToLine(input.current, item.line, item.character);
    } });
    return () => ide.onProblems?.();
  }, [ide.onProblems, path, language.problems]);

  useLayoutEffect(() => {
    if (active) currentTab.current?.scrollIntoView?.({ block: "nearest", inline: "nearest" });
  }, [active, path, language.connection, language.starting]);

  function reveal() {
    if (ide.explorer && host.current?.clientWidth && host.current.clientWidth < 520) ide.onToggleExplorer();
  }
  function jump(target: Target) {
    if (path === target.path && input.current) {
      locations.visit();
      jumpToLine(input.current, target.line, target.character);
      return;
    }
    select(target.path, target);
  }
  useOpenFile(repository, active, jump);
  function select(next: string, target?: Target) {
    if (next !== path) locations.visit();
    restoreLocation.current = !target && next !== path;
    if (next === settings.pinned) settings.pin(path ?? "");
    destination.current = target ?? null;
    setPath(next);
    setTabs(list => list.includes(next) ? list : [...list, next]);
    setRecent(list => [next, ...list.filter(file => file !== next)].slice(0, 12));
    reveal();
  }
  function close(file: string) {
    const remaining = tabs.filter(t => t !== file);
    if (!files.beforeClose(file)) return;
    if (file === settings.pinned) settings.pin("");
    if (file === path) {
      const next = remaining[Math.min(tabs.indexOf(file), remaining.length - 1)] ?? null;
      if (next === settings.pinned) settings.pin("");
      restoreLocation.current = true;
      setPath(next);
    }
    setTabs(remaining);
  }

  const bookmarks = useBookmarks({ repository, active, path, input, host, jump, reveal, ready: Boolean(language.doc) });
  const linked = repository !== folders.primary;
  const onAsk = (text: string) => ide.onAsk(linked
    ? "Source from linked checkout " + JSON.stringify(root) + ". Use the quoted code only. Agent tools point at a different checkout.\n" + text
    : text);
  const main = { ...ide, active, browse: finder?.setQuery, linked, recovery, onAsk, bookmarks: bookmarks.lines, input, language, jump, edits, settings: pair.renderer, repository, onText: language.onText };
  const secondary = { ...main, secondary: true, bookmarks: undefined, input: peer, onText: () => {},
    language: { ...language, connection: undefined, server: undefined, problems: emptyProblems } };
  return <div ref={host} className="ide-editor-deck">
    {active && finder && finder.query !== null &&
      <QuickOpen repository={repository} path={path} recent={recent} outline={outline}
        initialQuery={finder.query} onOpen={jump} onClose={() => finder.setQuery(null)} onCommands={finder.onCommands} />}
    <nav aria-label="Repository files" className="ide-project" hidden={!ide.explorer}>
      <div className="ide-project-head">
        <strong>Explorer</strong>
        <AddFolder folders={folders} />
        {finder && <button type="button" className="wb-icon" aria-label="Quick Open" title="Quick Open (⌘P / Ctrl+P)"
          onClick={() => finder.setQuery("")}><Search size={15} /></button>}
        <Refresh label="Refresh files" onClick={refresh} />
        <button type="button" className="wb-icon" aria-label="Hide explorer" title="Hide explorer" onClick={ide.onToggleExplorer}>
          <PanelLeft size={15} />
        </button>
      </div>
      <div className="wb-scroll">
        <FolderList folders={folders} />
        <button type="button" className="wb-row ide-directory" aria-expanded={expanded} onClick={() => setExpanded(!expanded)}>
          {expanded ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
          <FolderGlyph path={repository} root expanded={expanded} /><bdi title={repository}>{root}</bdi>
        </button>
        <div hidden={!expanded}>
          <Branch path="" context={context} marks={marks} selected={path} select={select} />
        </div>
      </div>
      <details>
        <summary>Outline</summary>
        {!outline.length && <Message>{path ? "No symbols found" : "Open a file to view symbols"}</Message>}
        {outline.map(({ line, name, character }, index) => <button type="button" key={index} className="wb-row"
          onClick={() => { reveal(); if (path) jump({ path, line, character: character ?? 0 }); }}>
          <bdi>{name}</bdi><span>{line + 1}</span>
        </button>)}
      </details>
      {bookmarks.explorer}
      <details>
        <summary>Timeline</summary>
        {!recent.length && <Message>Recently opened files will appear here</Message>}
        {recent.map(file => <button type="button" key={file} className="wb-row" onClick={() => select(file)}>
          <FileGlyph path={file} /><bdi title={file}>{file}</bdi>
        </button>)}
      </details>
    </nav>
    <div className="ide-file-stage" onKeyDownCapture={event => { pair.keys(event); if (!event.defaultPrevented) locations.shortcut(event); }}>
      <div className="ide-file-bar">
        {!ide.explorer && <button type="button" className="wb-icon" aria-label="Show explorer" title="Show explorer" onClick={ide.onToggleExplorer}>
          <PanelLeft size={16} />
        </button>}
        {locations.toolbar}
        <div role="group" aria-label="Open files" className="ide-tabs">
          {tabs.map(file => <div key={file} className="ide-file-tab" data-current={file === path}
            data-dirty={files.dirty.some(item => item.path === file)}
            onAuxClick={event => { if (event.button === 1) close(file); }}
            {...tabDrag(file, (from, to) => setTabs(list => moveTab(list, from, to)), pair.drag)}>
            <button type="button" ref={path === file ? currentTab : undefined} aria-label={"Open " + file}
              aria-current={file === path || undefined} title={file} onClick={() => select(file)}>
              <FileGlyph path={file} /><bdi>{file.split("/").at(-1)}</bdi>
            </button>
            <button type="button" className="wb-icon" aria-label={"Close " + file} title={"Close " + file} onClick={() => close(file)}>
              <X size={14} />
            </button>
          </div>)}
        </div>
        <SaveTabs files={files}/>
        {bookmarks.toggle}
        {pair.controls}
        {settings.select}
        {edits.undo}
        {!linked && <ServerMenu language={language} />}
      </div>
      {edits.notice}
      <RecoveryNotice recovery={recovery}/>
      <SaveFailures files={files} path={path} select={select}/>
      {path
        ? <DividerContext value={pair.divider}>
            <div className="ide-file-pair" key={edits.generation} {...pair.attributes}>
              <CodeFile key={path} context={context} path={path} ide={main} files={files}/>
              {pair.dual && <EditorDivider/>}
              {pair.dual && <CodeFile key={pair.secondKey} context={context} path={pair.secondPath} ide={secondary} files={files}/>}
              {pair.overlay}
            </div>
          </DividerContext>
        : <EmptyEditor root={root} repository={repository} ide={ide} finder={finder} recent={recent} select={select} />}
    </div>
  </div>;
}


function EmptyEditor({ root, repository, ide, finder, recent, select }: {
  root?: string; repository: string; ide: IDEOptions; finder?: FileFinder;
  recent: string[]; select: (file: string) => void;
}) {
  return <div className="ide-empty project-welcome">
    <h2>What should we work on?</h2>
    <p><bdi title={repository}>{root}</bdi></p>
    <div className="welcome-actions">
      {finder && <button type="button" className="welcome-primary" title="Open file (⌘P / Ctrl+P)" onClick={() => finder.setQuery("")}>
        <Search size={15} aria-hidden />Open file</button>}
      {ide.onNewChat && <button type="button" aria-label="Start a new chat" onClick={ide.onNewChat} disabled={ide.newChatDisabled}>
        <MessageSquarePlus size={15} aria-hidden />New chat</button>}
    </div>
    {!ide.explorer && <button type="button" onClick={ide.onToggleExplorer}>Browse files</button>}
    {recent.slice(0, 4).map(file => <button key={file} type="button" onClick={() => select(file)}>
      <FileGlyph path={file} /><bdi title={file}>{file}</bdi>
    </button>)}
  </div>;
}
