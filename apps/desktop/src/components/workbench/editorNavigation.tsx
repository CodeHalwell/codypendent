import { ArrowLeft, ArrowRight, SaveAll } from "lucide-react";
import { useRef, useState, type DragEvent, type KeyboardEvent, type RefObject } from "react";
import type { EditorControl } from "./editorControl.js";
import type { Buffers } from "./useBuffers.js";
import { positionAt } from "./language/suggestions.js";
import type { Target } from "./language/client.js";

type File = { path: string; start: number; end: number; scroll: number };

export function useLocations(path: string | null, input: RefObject<EditorControl | null>, jump: (target: Target) => void) {
  const positions = useRef(new Map<string, File>());
  const [back, previous] = useState<Target[]>([]);
  const [ahead, next] = useState<Target[]>([]);
  const moving = useRef(false);
  function remember() {
    const area = input.current;
    if (!area || !path) return;
    const { selectionStart: start, selectionEnd: end, scrollTop: scroll } = area;
    positions.current.set(path, { path, start, end, scroll });
    return { path, ...positionAt(area.value, start) };
  }
  function visit() {
    if (moving.current) return;
    const from = remember();
    if (!from) return;
    previous(stack => [...stack.slice(-99), from]);
    next([]);
  }
  function move(stack: Target[], backwards: boolean) {
    const to = stack.at(-1);
    if (!to) return;
    const from = remember();
    const push = backwards ? next : previous;
    if (from) push(items => [...items, from]);
    const pop = backwards ? previous : next;
    pop(stack.slice(0, -1));
    moving.current = true;
    try { jump(to); } finally { moving.current = false; }
  }
  function restore() {
    const file = path && positions.current.get(path);
    const area = input.current;
    if (!file || !area) return;
    area.setSelectionRange(file.start, file.end);
    area.scrollTop = file.scroll;
  }
  const toolbar = (back.length > 0 || ahead.length > 0) && <>
    <button className="wb-icon" type="button" title="Navigate back (⌘[)" aria-label="Navigate back" disabled={!back.length}
      onClick={() => move(back, true)}><ArrowLeft size={15} /></button>
    <button className="wb-icon" type="button" title="Navigate forward (⌘])" aria-label="Navigate forward" disabled={!ahead.length}
      onClick={() => move(ahead, false)}><ArrowRight size={15} /></button>
  </>;
  function shortcut(event: KeyboardEvent) {
    if (!event.metaKey || event.ctrlKey || event.shiftKey || event.altKey || event.nativeEvent.isComposing) return;
    if (event.key !== "[" && event.key !== "]") return;
    event.preventDefault();
    event.stopPropagation();
    const backwards = event.key === "[";
    move(backwards ? back : ahead, backwards);
  }
  return { visit, restore, toolbar, shortcut };
}

export function tabDrag(file: string, reorder: (from: string, to: string) => void, drag: (file: string) => void) {
  const type = "application/x-cody-editor-tab";
  return {
    draggable: true,
    onDragStart(event: DragEvent) {
      event.dataTransfer.effectAllowed = "move";
      event.dataTransfer.setData(type, file);
      event.dataTransfer.effectAllowed = "move";
      drag(file);
    },
    onDragEnd() { drag(""); },
    onDragOver(event: DragEvent) {
      if (event.dataTransfer.types.includes(type)) event.preventDefault();
    },
    onDrop(event: DragEvent) {
      const from = event.dataTransfer.getData(type);
      if (!from || from === file) return;
      event.preventDefault();
      drag("");
      reorder(from, file);
    },
  };
}

export function moveTab(tabs: string[], from: string, to: string) {
  const start = tabs.indexOf(from), end = tabs.indexOf(to);
  if (start < 0 || end < 0) return tabs;
  const next = [...tabs];
  next.splice(start, 1);
  next.splice(end, 0, from);
  return next;
}

export function SaveFailures({ files, path, select }: { files: Buffers; path: string | null; select: (path: string) => void }) {
  const failed = files.dirty.filter(file => file.error && file.path !== path);
  if (!failed.length) return null;
  return <div role="alert" className="wb-message">Unsaved changes · {failed.map(file =>
    <button type="button" key={file.path} title={file.error} onClick={() => select(file.path)}>
      Review {file.path}
    </button>)}
  </div>;
}

export function SaveTabs({ files }: { files: Buffers }) {
  if (files.dirty.length < 2) return null;
  return <button className="wb-icon" type="button" title="Save all modified files" aria-label="Save all modified files"
    disabled={files.dirty.some(file => file.saving)} onClick={() => void files.saveAll()}>
    <SaveAll size={15}/>{files.dirty.length}
  </button>;
}
