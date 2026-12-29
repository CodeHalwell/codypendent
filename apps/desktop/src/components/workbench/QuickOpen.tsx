import { useEffect, useId, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { createPortal, flushSync } from "react-dom";
import { invoke } from "@tauri-apps/api/core";
import { Braces, Search, X } from "lucide-react";
import { useFocusTrap } from "../../useFocusTrap.js";
import { FileGlyph } from "./FileIcon.js";
import { requirePageKey } from "./pageKey.js";
import { quickMatches, type OutlineEntry } from "./quickMatch.js";
import type { Target } from "./language/client.js";
import "./quickOpen.css";

interface Props {
  repository: string;
  path: string | null;
  recent: readonly string[];
  outline: readonly OutlineEntry[];
  initialQuery?: string;
  onOpen: (target: Target) => void;
  onClose: () => void;
  onCommands?: () => void;
}

interface Index { paths: string[]; limited: boolean; skipped: number }

function useFileIndex(repository: string, enabled: boolean) {
  const [result, set] = useState<{ repository: string; data?: Index; error?: string }>();
  const current = result?.repository === repository ? result : undefined;
  useEffect(() => {
    if (!enabled || current) return;
    let active = true;
    async function load() {
      try {
        const data = await invoke<Index>("workspace_file_index", { repository, pageKey: requirePageKey() });
        if (active) set({ repository, data });
      } catch (error) {
        if (active) set({ repository, error: String(error) });
      }
    }
    if (window.__CODY_WORKBENCH_PAGE__) void load();
    else window.addEventListener("cody-workbench-ready", load, { once: true });
    return () => { active = false; window.removeEventListener("cody-workbench-ready", load); };
  }, [repository, enabled, current]);
  if (!current && enabled && !window.__CODY_WORKBENCH_PAGE__) {
    return { repository, error: "Waiting for the desktop workspace.", data: undefined };
  }
  return current;
}

function Match({ target, recent }: { target: Target; recent: boolean }) {
  const { path, name, line, character } = target;
  const split = path.lastIndexOf("/") + 1;
  return <>
    {name ? <Braces size={15} aria-hidden /> : <FileGlyph path={path} />}
    <bdi>{name ?? path.slice(split)}</bdi>
    <small><bdi>{name ? path : path.slice(0, Math.max(0, split - 1))}</bdi></small>
    {name || line || character ? <small>Ln {line + 1} · Col {character + 1}</small>
      : recent && <small>Recent</small>}
  </>;
}

export function QuickOpen({ repository, path, recent, outline, initialQuery = "", onOpen, onClose, onCommands }: Props) {
  const dialog = useRef<HTMLDivElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState(initialQuery);
  const [selected, select] = useState(0);
  const id = useId();
  const symbols = query.trimStart().startsWith("@");
  const index = useFileIndex(repository, !symbols);
  const files = useMemo(() => [...new Set([...recent, ...(index?.data?.paths ?? [])])], [index, recent]);
  const matches = useMemo(() => quickMatches(query, files, path, outline), [query, files, path, outline]);
  const row = Math.min(selected, matches.length - 1);
  useEffect(() => { setQuery(initialQuery); select(0); }, [initialQuery]);
  useFocusTrap(dialog, { active: true, initialFocus: input, onEscape: onClose });
  useEffect(() => {
    document.getElementById(id + row)?.scrollIntoView?.({ block: "nearest" });
  }, [id, row, matches]);

  function open(target: Target) {
    flushSync(onClose);
    onOpen(target);
  }
  function change(text: string) {
    if (text.startsWith(">") && onCommands) {
      onClose();
      onCommands();
      return;
    }
    setQuery(text);
    select(0);
    input.current?.focus();
  }
  function navigate(event: KeyboardEvent) {
    if (!matches.length || event.nativeEvent.isComposing) return;
    const count = matches.length;
    if (event.key === "Enter") open(matches[row]);
    else if (event.key === "ArrowDown") select((row + 1) % count);
    else if (event.key === "ArrowUp") select((row + count - 1) % count);
    else if (event.key === "PageDown") select(Math.min(count - 1, row + 8));
    else if (event.key === "PageUp") select(Math.max(0, row - 8));
    else return;
    event.preventDefault();
  }

  return createPortal(<div className="quick-overlay" onMouseDown={e => { if (e.target === e.currentTarget) onClose(); }}>
    <div className="quick-open" role="dialog" aria-label="Quick Open" aria-modal="true" ref={dialog}>
      <div className="quick-query">
        <Search size={17} aria-hidden />
        <input ref={input} role="combobox" aria-label="Quick Open" value={query} autoComplete="off" spellCheck={false}
          placeholder="Search files by name or path" aria-autocomplete="list" aria-expanded="true"
          aria-controls={id} aria-activedescendant={row >= 0 ? id + row : undefined}
          onChange={e => change(e.target.value)} onKeyDown={navigate} />
        <button type="button" aria-label="Close Quick Open" onClick={onClose}><X size={16}/></button>
      </div>
      {!symbols && <IndexStatus index={index} />}
      {!matches.length && (symbols || index?.data) && <p role="status">
        {symbols ? (path ? "No matching symbols" : "Open a file to search its symbols") : "No matching files"}
      </p>}
      <div id={id} role="listbox" aria-label={symbols ? "Symbols" : "Files"}>
        {matches.map((target, i) => <div key={i} id={id + i} role="option" aria-selected={i === row}
          title={target.path} onClick={() => open(target)}>
          <Match target={target} recent={recent.includes(target.path)} />
        </div>)}
      </div>
      <div className="quick-tools">
        <button type="button" onClick={() => change(symbols ? "" : "@")}>{symbols ? "Files" : "@ Symbols"}</button>
        {onCommands && <button type="button" onClick={() => change(">")}>&gt; Commands</button>}
        <span>file:line:column</span>
      </div>
    </div>
  </div>, document.body);
}

function IndexStatus({ index }: { index: ReturnType<typeof useFileIndex> }) {
  if (!index) return <p role="status">Finding files…</p>;
  if (index.error) return <p role="alert">{index.error}</p>;
  if (index.data?.limited || index.data?.skipped) return <p role="status">Some project files could not be listed.</p>;
  return null;
}
