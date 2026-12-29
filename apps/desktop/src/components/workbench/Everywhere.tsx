import { useEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { createPortal, flushSync } from "react-dom";
import { invoke } from "@tauri-apps/api/core";
import { Braces, Command, Search, X } from "lucide-react";
import { completePaletteEntries, filterPalette, type PaletteEntry } from "../CommandPalette.js";
import { useFocusTrap } from "../../useFocusTrap.js";
import { FileGlyph } from "./FileIcon.js";
import { requirePageKey } from "./pageKey.js";
import { quickMatches, ranked, score } from "./quickMatch.js";
import { workspaceFolders } from "./WorkspaceFolders.js";
import type { Target } from "./language/client.js";
import "./quickOpen.css";
import { Discovery } from "./Discovery.js";

interface Props {
  discover?: boolean;
  ask?: (text: string) => void;
  repository?: string;
  entries: PaletteEntry[];
  run: (id: string) => void;
  open: (root: string, point: Target) => void;
  close: () => void;
}
type Symbols = Target & { name: string; kind: string };
interface Index { paths?: string[]; symbols?: Symbols[]; limited: boolean; skipped: number }
interface Part { root: string; data?: Index; error?: string }
type Hit = { label: string; detail: string; command: string } | { label: string; detail: string; root: string; point: Target };
const tabs = ["All", "Files", "Classes", "Symbols", "Actions", "Code"] as const;
type Tab = typeof tabs[number];
const types = new Set(["class", "interface", "struct", "enum", "trait", "protocol", "record", "object", "type"]);

function useIndex(repository?: string) {
  const [parts, append] = useState<Part[]>([]);
  const [loading, busy] = useState(!!repository);
  useEffect(() => {
    append([]);
    busy(!!repository);
    if (!repository) return;
    let current = true;
    const add = (part: Part) => { if (current) append(list => [...list, part]); };
    async function load(root: string, command: string) {
      try {
        const data = await invoke<Index>(command, { repository: root, pageKey: requirePageKey() });
        add({ root, data });
      } catch (error) { add({ root, error: String(error) }); }
    }
    async function scan(primary: string) {
      const folders = await workspaceFolders(primary).catch(error => {
        add({ root: primary, error: String(error) });
        return [primary];
      });
      for (const command of ["workspace_file_index", "workspace_definitions"]) {
        for (const root of folders) {
          if (!current) return;
          await load(root, command);
        }
      }
      if (current) busy(false);
    }
    void scan(repository);
    return () => { current = false; };
  }, [repository]);
  return { parts, loading };
}

function candidates(part: Part, tab: Tab, query: string): Hit[] {
  const { root, data } = part;
  const files = data?.paths && (tab === "Files" || tab === "All")
    ? quickMatches(query, data.paths, null, []) : [];
  const symbols = data?.symbols && tab !== "Files" && tab !== "Actions"
    ? ranked(tab === "Classes" ? data.symbols.filter(s => types.has(s.kind)) : data.symbols, query, s => s.name) : [];
  const folder = root.split(/[/\\]/).at(-1);
  return [...files, ...symbols].map(point => ({
    point, root, label: point.name ?? point.path,
    detail: point.name ? folder + " / " + point.path + ":" + (point.line + 1) : String(folder),
  }));
}

export function matches(parts: Part[], entries: PaletteEntry[], tab: Tab, query: string) {
  const commands = tab === "Actions" || tab === "All" ? filterPalette(entries, query).map(entry => ({
    label: entry.title, detail: entry.key === "—" ? entry.group : entry.key, command: entry.id,
  })) : [];
  const results = parts.flatMap(p => candidates(p, tab, query));
  const rows = query.trim() || tab !== "All" ? [...commands, ...results] :
    [...commands.slice(0, 5), ...results.slice(0, 12), ...commands.slice(5), ...results.slice(12)];
  const term = query.trim().toLowerCase().replace(/:\d+(?::\d+)?$/, "");
  if (term) rows.sort((a, b) => score(a.label, term) - score(b.label, term));
  return rows.slice(0, 100);
}

function Hint({ parts, loading, tab }: { parts: Part[]; loading: boolean; tab: Tab }) {
  if (tab === "Actions") return null;
  const issue = parts.find(p => p.error);
  const limited = parts.some(p => p.data?.limited || p.data?.skipped);
  return <>
    {issue && <p role="alert">{issue.root} · {issue.error}</p>}
    {loading && <p role="status">Indexing workspace…</p>}
    {limited && <p>Partial index · some files were skipped or the scan limit was reached.</p>}
  </>;
}

function inputProps(intent: boolean, size: number, row: number) {
  if (intent) return { role: "searchbox" };
  return { role: "combobox", "aria-expanded": !!size, "aria-controls": "everywhere-results",
    "aria-activedescendant": size ? "result-" + row : undefined };
}

export function Everywhere({ repository, entries, close, run, open, discover, ask }: Props) {
  const dialog = useRef<HTMLDivElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const [tab, switchTab] = useState<Tab>(discover ? "Code" : "All");
  const [submission, submit] = useState(0);
  const intent = tab === "Code";
  const [query, change] = useState("");
  const [selected, select] = useState(0);
  const { parts, loading } = useIndex(intent ? undefined : repository);
  const commands = useMemo(() => completePaletteEntries(entries).filter(c => c.id !== "editor:everywhere"), [entries]);
  const rows = useMemo(() => tab === "Code" ? [] : matches(parts, commands, tab, query), [parts, commands, tab, query]);
  const row = Math.max(0, Math.min(selected, rows.length - 1));
  useFocusTrap(dialog, { active: true, initialFocus: input, onEscape: close });
  useEffect(() => { dialog.current?.querySelector('[aria-selected="true"]')?.scrollIntoView?.({ block: "nearest" }); }, [row]);
  function choose(hit: Hit) {
    flushSync(close);
    if ("command" in hit) run(hit.command);
    else open(hit.root, hit.point);
  }
  function scope(next: Tab) {
    if (next !== tab) submit(0);
    switchTab(next);
    select(0);
    input.current?.focus();
  }
  function codeKeys(event: KeyboardEvent) {
    if (event.key === "Enter") submit(n => n + 1);
    else if (event.key === "ArrowDown") {
      const row = dialog.current?.querySelector<HTMLButtonElement>('.discovery-results [aria-pressed="true"], .impact-focus button');
      if (!row) return;
      row.focus();
    } else return;
    event.preventDefault();
    event.stopPropagation();
  }
  function keys(event: KeyboardEvent) {
    if (event.nativeEvent.isComposing) return;
    if (intent) return codeKeys(event);
    const direction = event.shiftKey ? -1 : 1;
    const size = rows.length || 1;
    switch (event.key) {
      case "Tab": scope(tabs[(tabs.indexOf(tab) + direction + tabs.length) % tabs.length]); break;
      case "Enter": if (rows[row]) choose(rows[row]); break;
      case "ArrowDown": select((row + 1) % size); break;
      case "ArrowUp": select((row + size - 1) % size); break;
      default: return;
    }
    event.stopPropagation();
    event.preventDefault();
  }
  return createPortal(<div className="quick-overlay" onMouseDown={e => { if (e.target === e.currentTarget) close(); }}>
    <div className="quick-open search-everywhere" role="dialog" aria-label="Search Everywhere" aria-modal="true" ref={dialog}>
      <div className="quick-query"><Search size={16} />
        <input ref={input} {...inputProps(intent, rows.length, row)} aria-label="Search Everywhere" value={query} placeholder={intent ? "Describe behaviour or enter a symbol…" : "Search Everywhere"}
          autoComplete="off"
          onChange={e => { change(e.target.value); select(0); }} onKeyDownCapture={keys} />
        <button type="button" aria-label="Close search" onClick={close}><X size={15} /></button>
      </div>
      <div className="quick-tools">{tabs.map(t => <button key={t} type="button" aria-pressed={tab === t} onClick={() => scope(t)}>{t}</button>)}<span>{intent ? "Enter to search · ↓ Results" : "Tab ↹"}</span></div>
      {intent ? (repository ? <Discovery key={repository} repository={repository} query={query} submit={submission}
        startTrace={name => { change(name + " -> "); input.current?.focus(); }}
        ask={ask && (text => { flushSync(close); ask(text); })}
        open={(root, site) => choose({ root, point: { path: site.path, line: site.line - 1, character: 0 }, label: site.name, detail: site.path })}/>
        : <p>Choose a project to search code.</p>) : <>
      <div id="everywhere-results" role="listbox" aria-label="Results">
        {rows.map((hit, i) => <div key={i} role="option" id={"result-" + i} aria-selected={i === row} onMouseDown={e => e.preventDefault()}
          onClick={() => choose(hit)} onMouseMove={() => select(i)} title={"command" in hit ? hit.label : hit.root + "/" + hit.point.path}>
          {"command" in hit ? <Command size={14} /> : hit.point.name ? <Braces size={15} /> : <FileGlyph path={hit.point.path} />}
          <bdi>{hit.label}</bdi><small>{hit.detail}</small>
        </div>)}
      </div>
      {!loading && !rows.length && <p>{!repository && tab !== "Actions" ? "Choose a project to search files and symbols." : "No matching results."}</p>}
      <Hint parts={parts} tab={tab} loading={loading} />
      <div className="quick-tools"><span>↑↓ Select · Enter Open · Esc Close</span></div></>}
    </div>
  </div>, document.body);
}
