import type { EditorControl } from "./editorControl.js";
import { ChevronDown, ChevronUp, X } from "lucide-react";
import { useState, type KeyboardEvent, type RefObject } from "react";
import { offsetAt } from "./language/suggestions.js";

type Mode = "find" | "line";

function findMatch(text: string, query: string, selection: EditorControl, reverse: boolean) {
  if (reverse) {
    const start = selection.selectionStart - 1;
    const index = start < 0 ? -1 : text.lastIndexOf(query, start);
    return index < 0 ? text.lastIndexOf(query) : index;
  }
  const index = text.indexOf(query, selection.selectionEnd);
  return index < 0 ? text.indexOf(query) : index;
}

export function useEditorSearch(input: RefObject<EditorControl | null>, text: string, lineHeight: number) {
  const [mode, setMode] = useState<Mode>();
  const [query, setQuery] = useState("");
  const [status, setStatus] = useState("");
  const close = () => {
    setMode(undefined);
    input.current?.focus();
  };
  function key(event: KeyboardEvent) {
    if ((!event.metaKey && !event.ctrlKey) || event.altKey || event.shiftKey || event.nativeEvent.isComposing) return false;
    const command = event.key.toLowerCase();
    if (command !== "f" && command !== "g") return false;
    event.preventDefault();
    event.stopPropagation();
    const area = input.current!;
    const selection = text.slice(area.selectionStart, area.selectionEnd);
    setMode(command === "f" ? "find" : "line");
    setQuery(command === "f" && selection.length < 200 && !selection.includes("\n") ? selection : "");
    setStatus("");
    return true;
  }
  function select(start: number, length: number) {
    const area = input.current!;
    area.setSelectionRange(start, start + length);
    if (area.point) return;
    const lines = text.slice(0, start).split("\n");
    area.scrollTop = Math.max(0, (lines.length - 4) * lineHeight);
    area.scrollLeft = Math.max(0, ((lines.at(-1)?.length ?? 0) - 12) * area.offsetLeft / 7);
  }
  function go() {
    const match = /^(\d+)(?::(\d+))?$/.exec(query.trim());
    const line = Number(match?.[1]) - 1;
    const character = Number(match?.[2] || 1) - 1;
    const lines = text.split("\n");
    if (!match || line < 0 || line >= lines.length || character < 0) return setStatus("Invalid line");
    select(offsetAt(text, { line, character }), 0);
    close();
  }
  function search(reverse = false) {
    if (mode === "line") return go();
    if (!query || !input.current) return;
    const found = findMatch(text, query, input.current, reverse);
    if (found < 0) return setStatus("No matches");
    select(found, query.length);
    setStatus("Ln " + text.slice(0, found).split("\n").length);
  }
  const label = mode === "line" ? "Go to line" : "Find in file";
  const panel = mode && <div className="ide-find" key={mode} role="search" aria-label={label} onKeyDown={event => {
    event.stopPropagation();
    if (event.key === "Escape") close();
    if (event.key === "Enter" && event.target instanceof HTMLInputElement) {
      event.preventDefault();
      search(event.shiftKey);
    }
  }}>
    <input autoFocus aria-label={label} placeholder={mode === "line" ? "Line or line:column" : label} value={query}
      onFocus={event => event.target.select()} onChange={event => { setQuery(event.target.value); setStatus(""); }}/>
    <span role="status">{status}</span>
    {mode === "find" && <button type="button" aria-label="Previous match" onClick={() => search(true)}><ChevronUp size={14}/></button>}
    <button type="button" aria-label={mode === "find" ? "Next match" : "Jump"} onClick={() => search()}><ChevronDown size={14}/></button>
    <button type="button" aria-label="Close search" onClick={close}><X size={14}/></button>
  </div>;
  return { key, panel };
}
