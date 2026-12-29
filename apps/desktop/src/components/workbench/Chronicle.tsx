import type { EditorControl } from "./editorControl.js";
import { useEffect, useRef, useState, type RefObject } from "react";
import { createPortal } from "react-dom";
import { invoke } from "@tauri-apps/api/core";
import { GitCommitHorizontal, History, X } from "lucide-react";
import { useFocusTrap } from "../../useFocusTrap.js";
import { requirePageKey } from "./pageKey.js";
import "./quickOpen.css";
import "./chronicle.css";

interface Revision { at: number; text: string }
interface Attribution { hash: string; author: string; summary: string; time: number }
interface File { repository: string; path: string }

function useRecord<T>(command: string, { repository, path }: File, line?: number) {
  const [result, set] = useState<{ data?: T; error?: string }>({});
  useEffect(() => {
    let current = true;
    set({});
    const timer = window.setTimeout(async () => {
      try {
        const data = await invoke<T>(command, { pageKey: requirePageKey(), repository, path, line });
        if (current) set({ data });
      } catch (error) { if (current) set({ error: String(error) }); }
    }, line ? 280 : 0);
    return () => { current = false; window.clearTimeout(timer); };
  }, [repository, command, path, line]);
  return result;
}

interface CurrentLine extends File {
  line: number;
  length: number;
  input: RefObject<EditorControl | null>;
}

export function Credit({ input, length, ...props }: CurrentLine) {
  const { data, error } = useRecord<Attribution>("workspace_blame", props, props.line);
  const label = useRef<HTMLSpanElement>(null);
  useEffect(() => {
    const node = label.current;
    const source = node?.parentElement;
    if (!node || !source) return;
    function position() {
      const point = input.current?.point?.({ line: props.line - 1, character: length });
      const text = source!.querySelector<HTMLElement>(".ide-source-row[data-current=true] .ide-line-text");
      const rect = text?.getBoundingClientRect();
      const top = point?.top ?? (rect && rect.top - source!.getBoundingClientRect().top);
      const left = point?.left ?? (rect && rect.right - source!.getBoundingClientRect().left);
      if (left === undefined || top === undefined || source!.clientWidth - left < 115) {
        node!.style.cssText = "bottom:4px;right:8px;max-width:85%;background:var(--ide-file-surface)";
        return;
      }
      Object.assign(node!.style, { bottom: "", right: "8px", background: "", top: top + "px", left: Math.max(0, left + 26) + "px" });
    }
    position();
    const observer = typeof ResizeObserver === "undefined" ? undefined : new ResizeObserver(position);
    observer?.observe(source);
    source.addEventListener("scroll", position, true);
    return () => { observer?.disconnect(); source.removeEventListener("scroll", position, true); };
  }, [input, length, props.line, data]);
  const info = data ? [data.author, data.time && new Date(data.time * 1000).toLocaleDateString(), data.summary, data.hash].filter(Boolean).join(" · ")
    : error ? "Blame unavailable" : "Reading Git…";
  return <span className="git-credit" ref={label} title={error || info}>L{props.line} · {info}</span>;
}

export function Blame({ onHistory, toggle, enabled }: { onHistory: () => void; toggle: () => void; enabled: boolean }) {
  return <>
    <button type="button" aria-label="Inline Git blame" title="Show Git blame for the current line"
      aria-pressed={enabled} onClick={toggle}><GitCommitHorizontal size={15} /></button>
    <button type="button" onClick={onHistory} aria-label="Local history" title="Local history"><History size={15} /></button>
  </>;
}

export function changeRange(current: string, previous: string) {
  const a = current.split("\n"), b = previous.split("\n");
  let start = 0, end = 0;
  while (start < a.length && a[start] === b[start]) start++;
  while (end < Math.min(a.length, b.length) - start && a.at(-end - 1) === b.at(-end - 1)) end++;
  return { line: start + 1, from: a.slice(start, a.length - end), to: b.slice(start, b.length - end) };
}

function Comparison({ current, previous }: { current: string; previous: string }) {
  const { line, from, to } = changeRange(current, previous);
  if (!from.length && !to.length) return <p>This revision matches the open file.</p>;
  return <div className="version-comparison">
    <p>From line {line} · {from.length} current lines → {to.length} restored</p>
    <pre><del>{from.map(l => "− " + l).join("\n")}</del><ins>{to.map(l => "+ " + l).join("\n")}</ins></pre>
  </div>;
}

export function Chronicle({ current, onClose, onRestore, persistent, ...file }: File & { persistent?: boolean; current: string; onClose: () => void; onRestore: (text: string) => void }) {
  const modal = useRef<HTMLDivElement>(null);
  useFocusTrap(modal, { active: true, onEscape: onClose });
  const { data, error } = useRecord<Revision[]>("workspace_history", file);
  const [index, select] = useState(0);
  const version = data?.[index];
  return createPortal(<div className="quick-overlay" onMouseDown={e => { if (e.target === e.currentTarget) onClose(); }}>
    <div className="quick-open" role="dialog" aria-modal="true" aria-label="Local history" ref={modal}>
      <div className="quick-query"><History size={16} />Local history
        <button type="button" aria-label="Close history" onClick={onClose}><X size={16} /></button></div>
      <p>{file.path} · Up to 24 prior saves {persistent ? "with local recovery" : "during this app session"}</p>
      {error && <p role="alert">{error}</p>}
      {!data && !error && <p>Reading history…</p>}
      {data?.length === 0 && <p>Save a change in Codypendent to capture a revision.</p>}
      {version && <>
        <div className="quick-tools">
          <select aria-label="Revision" value={index} onChange={e => select(Number(e.target.value))}>
            {data?.map((v, i) => <option key={i} value={i}>Before save {data.length - i} · {new Date(v.at).toLocaleString()}</option>)}
          </select>
          <button type="button" disabled={current === version.text} onClick={() => onRestore(version.text)}>Restore into editor</button>
        </div>
        <Comparison current={current} previous={version.text} />
        <p>Review the restored draft and save to update the file.</p>
      </>}
    </div>
  </div>, document.body);
}
