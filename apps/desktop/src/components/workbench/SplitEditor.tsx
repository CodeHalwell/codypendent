import { createContext, useContext, useLayoutEffect, useRef, useState, type CSSProperties, type KeyboardEvent, type PointerEvent, type RefObject } from "react";
import { Columns2, LayoutPanelLeft, Rows2 } from "lucide-react";
import { defaults, type Direction, type useTabsSession } from "./FileSessions.js";
import type { useEditorPreferences } from "./useEditorPreferences.js";
import { mediaPath } from "./EditorPreview.js";
import "./splitEditor.css";

interface Setup {
  session: ReturnType<typeof useTabsSession>;
  settings: ReturnType<typeof useEditorPreferences>;
  path: string | null;
  tabs: string[];
  select: (path: string) => void;
}
interface Divider {
  vertical: boolean;
  ratio: number;
  set: (position: number) => void;
}
export const DividerContext = createContext<Divider | null>(null);

function resize(event: PointerEvent<HTMLDivElement>, { vertical, set }: Divider) {
  const bounds = event.currentTarget.parentElement!.getBoundingClientRect();
  const length = vertical ? bounds.width : bounds.height;
  const offset = vertical ? event.clientX - bounds.left : event.clientY - bounds.top;
  if (length) set(Math.round(offset / length * 100));
}

function keyResize(event: KeyboardEvent, { ratio, set, vertical }: Divider) {
  const amount = event.shiftKey ? 10 : 2;
  if (event.key === (vertical ? "ArrowRight" : "ArrowDown")) set(ratio + amount);
  else if (event.key === (vertical ? "ArrowLeft" : "ArrowUp")) set(ratio - amount);
  else if (event.key === "Home") set(20);
  else if (event.key === "End") set(80);
  else if (event.key === "Enter") set(50);
  else return;
  event.preventDefault();
  event.stopPropagation();
}

export function EditorDivider() {
  const divider = useContext(DividerContext);
  if (!divider) return null;
  const { ratio, set, vertical } = divider;
  return <div className="editor-divider" role="separator" tabIndex={0}
    title="Drag or use arrow keys to resize · Double-click to reset"
    aria-label="Resize editors" aria-orientation={vertical ? "vertical" : "horizontal"}
    aria-valuemin={20} aria-valuemax={80} aria-valuenow={ratio}
    onKeyDown={event => keyResize(event, divider)}
    onDoubleClick={() => set(50)}
    onPointerDown={event => {
      if (event.button !== 0) return;
      event.currentTarget.setPointerCapture(event.pointerId);
      event.preventDefault();
    }}
    onPointerMove={event => {
      if (event.currentTarget.hasPointerCapture?.(event.pointerId)) resize(event, divider);
    }}/>;
}

function useDirection(host: RefObject<HTMLDivElement | null>, path: string | null, direction: Direction) {
  const [narrow, stack] = useState(false);
  useLayoutEffect(() => {
    const target = host.current;
    if (!target || direction !== "auto") return;
    const measure = () => stack(target.clientWidth > 0 && target.clientWidth < 700);
    measure();
    if (!window.ResizeObserver) return;
    const observer = new ResizeObserver(measure);
    observer.observe(target);
    return () => observer.disconnect();
  }, [direction, host, path]);
  return direction === "auto" ? !narrow : direction === "columns";
}

function focusEditor(root: HTMLElement | null, pinned: boolean, side?: number) {
  if (!root) return;
  const groups = root.querySelectorAll<HTMLElement>(pinned ? ":scope > .wb-editor" : ".ide-split-code > .ide-rich");
  const target = groups[side ?? (groups[0]?.contains(document.activeElement) ? 1 : 0)];
  if (!target) return;
  const area = target.querySelector<HTMLElement>(".cm-content, textarea") ?? target.querySelector<HTMLElement>("select, button:enabled");
  (area ?? target).focus();
}

interface Layout extends Setup {
  split: boolean;
  dual: boolean;
  vertical: boolean;
  toggle: () => void;
  orient: (axis: Direction) => void;
  focus: (side?: number) => void;
}

function keys(event: KeyboardEvent, layout: Layout) {
  if (!layout.path || event.altKey || event.shiftKey || event.nativeEvent.isComposing) return;
  const mod = event.metaKey || event.ctrlKey;
  if (mod && event.key === "\\") layout.toggle();
  else if (!layout.split) return;
  else if (!mod && event.key === "F6") layout.focus();
  else if (mod && event.key === "1") layout.focus(0);
  else if (mod && event.key === "2") layout.focus(1);
  else return;
  event.preventDefault();
  event.stopPropagation();
}

function SplitMenu({ layout }: { layout: Layout }) {
  const { split, settings, vertical, session } = layout;
  const [open, expand] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  const host = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    if (!open) return;
    const dismiss = (event: Event) => {
      if (event.target instanceof Node && !host.current?.contains(event.target)) expand(false);
    };
    document.addEventListener("pointerdown", dismiss, true);
    document.addEventListener("focusin", dismiss, true);
    return () => {
      document.removeEventListener("pointerdown", dismiss, true);
      document.removeEventListener("focusin", dismiss, true);
    };
  }, [open]);
  const close = (action: () => void) => {
    expand(false);
    action();
  };
  return <div className="editor-layout" ref={host}
    onKeyDown={event => { if (event.key === "Escape") { expand(false); trigger.current?.focus(); } }}>
    <button type="button" className="wb-icon" ref={trigger} aria-label="Editor layout" aria-expanded={open}
      title="Editor layout · Drag a tab into the editor to split it" onClick={() => expand(!open)}><LayoutPanelLeft size={15}/></button>
    {open && <div className="editor-layout-menu" style={{ left: Math.max(4, (trigger.current?.offsetLeft ?? 0) - 250) }}>
      <button type="button" disabled={!layout.path && !split} onClick={() => close(layout.toggle)}>{split ? "Close split" : "Open split"} <kbd>⌘/Ctrl + \</kbd></button>
      {split && <>
        <button type="button" onClick={() => close(() => layout.orient(vertical ? "rows" : "columns"))}>
          {vertical ? <Rows2 size={15}/> : <Columns2 size={15}/>}
          {vertical ? "Stack editors" : "Place editors side by side"}
        </button>
        <button type="button" onClick={() => close(() => layout.focus(0))}>Focus first editor <kbd>⌘/Ctrl + 1</kbd></button>
        <button type="button" onClick={() => close(() => layout.focus(1))}>Focus second editor <kbd>⌘/Ctrl + 2</kbd></button>
        {settings.pinned && <button type="button" onClick={() => close(() => layout.select(settings.pinned))}>Swap editors</button>}
        <button type="button" onClick={() => close(() => session.resize(defaults))}>Reset split layout</button>
        <small>F6 switches focus. Drag the divider or use its arrow keys to resize.</small>
      </>}
      <label><input type="checkbox" checked={session.remember} onChange={session.toggle}/>Remember open tabs</label>
      <small>Save this folder’s layout and up to 64 relative file names locally. Hidden and sensitive names are excluded.</small>
      {session.error && <small role="alert">{session.error}</small>}
    </div>}
  </div>;
}

function DropTargets({ drop }: { drop: (direction: Direction) => void }) {
  const [over, highlight] = useState<Direction>();
  function zone(direction: Direction, title: string) {
    return <div data-active={over === direction} className={"split-" + direction}
      onDragOver={event => { event.preventDefault(); event.dataTransfer.dropEffect = "move"; highlight(direction); }}
      onDragLeave={() => highlight(undefined)}
      onDrop={event => { event.preventDefault(); event.stopPropagation(); drop(direction); }}>
      {direction === "columns" ? <Columns2 size={20}/> : <Rows2 size={20}/>} {title}
    </div>;
  }
  return <div className="editor-drop">
    {zone("columns", "Split right")}
    {zone("rows", "Split below")}
  </div>;
}

export function useSplitEditor(setup: Setup) {
  const root = useRef<HTMLDivElement>(null);
  const [dragging, drag] = useState("");
  const { path, tabs, settings, session } = setup;
  const { geometry, resize } = session;
  const vertical = useDirection(root, path, geometry.direction);
  const split = settings.options.split;
  const dual = split && (!!settings.pinned || (!!path && (mediaPath.test(path) || /\.ipynb$/i.test(path))));
  const divider: Divider = {
    ratio: geometry.ratio, vertical,
    set: ratio => resize({ ...geometry, ratio: Math.min(80, Math.max(20, ratio)) }),
  };
  const orient = (direction: Direction) => resize({ ...geometry, direction });
  const toggle = () => settings.update({ advanced: split ? settings.options.advanced : true, split: !split });
  const layout = { ...setup, split, dual, vertical, toggle, orient, focus: (side?: number) => focusEditor(root.current, dual, side) };
  function drop(direction: Direction) {
    drag("");
    if (!dragging || !tabs.includes(dragging)) return;
    orient(direction);
    if (!split) toggle();
    settings.pin(dragging === path ? "" : dragging);
  }
  const renderer = split
    ? { ...settings, pinned: dual ? settings.pinned || path || "" : "", options: { ...settings.options, advanced: true } }
    : settings;
  const secondPath = settings.pinned || path || "";
  const secondKey = settings.pinned || secondPath + "\0linked";
  const attributes = {
    ref: root,
    "data-dual": dual,
    "data-direction": vertical ? "columns" : "rows",
    style: { "--editor-split": geometry.ratio + "%" } as CSSProperties,
  };
  return {
    attributes, divider, dual, drag, renderer, secondKey, secondPath, keys: (event: KeyboardEvent) => keys(event, layout),
    controls: <SplitMenu layout={layout}/>,
    overlay: dragging && <DropTargets drop={drop}/>,
  };
}
