import { useLayoutEffect, useRef, useState, type KeyboardEvent, type RefObject } from "react";
import { EditorDivider } from "./SplitEditor.js";
import { EditorView, basicSetup } from "codemirror";
import { Compartment, EditorSelection, EditorState, StateEffect, Transaction, type Extension } from "@codemirror/state";
import { HighlightStyle, LanguageDescription, syntaxHighlighting } from "@codemirror/language";
import { languages } from "@codemirror/language-data";
import { tags } from "@lezer/highlight";
import { selectNextOccurrence } from "@codemirror/search";
import { indentWithTab } from "@codemirror/commands";
import { autocompletion } from "@codemirror/autocomplete";
import { keymap, lineNumbers } from "@codemirror/view";
import { mapGutters, observeMapTheme, useStickyScopes } from "./language/stickyScopes.js";
import { positionAt, offsetAt } from "./language/suggestions.js";
import type { EditorControl } from "./editorControl.js";
import type { Position } from "./language/client.js";
import type { Options } from "./useEditorPreferences.js";

interface EditorProps {
  label: string;
  path: string;
  value: string;
  options: Options;
  control: RefObject<EditorControl | null>;
  readOnly: boolean;
  lsp: boolean;
  problems: Map<number, number>;
  bookmarks?: ReadonlySet<number>;
  onChange?: (text: string) => void;
  onType: (text: string | null) => void;
  onSelection: (area: EditorControl) => void;
  onKey: (event: KeyboardEvent) => void;
  onPoint: (point: Position | undefined, event: MouseEvent) => void;
  onBlur: () => void;
  onLeave: () => void;
}

function controller(view: EditorView): EditorControl {
  return {
    get value() { return view.state.doc.toString(); },
    get selectionStart() { return view.state.selection.main.from; },
    get selectionEnd() { return view.state.selection.main.to; },
    get selectionDirection() { return view.state.selection.main.head === this.selectionStart ? "backward" : "forward"; },
    get clientHeight() { return view.dom.clientHeight; },
    get clientWidth() { return view.dom.parentElement?.parentElement?.clientWidth ?? view.dom.clientWidth; },
    get scrollTop() { return view.scrollDOM.scrollTop; },
    set scrollTop(y) { view.scrollDOM.scrollTop = y; },
    get scrollLeft() { return view.scrollDOM.scrollLeft; },
    set scrollLeft(x) { view.scrollDOM.scrollLeft = x; },
    offsetLeft: 0,
    focus() { view.focus(); },
    execute: command => command(view),
    get selectionCount() { return view.state.selection.ranges.length; },
    setSelectionRange(start, end, direction) {
      const length = view.state.doc.length;
      const from = Math.min(start ?? 0, length), to = Math.min(end ?? 0, length);
      const selection = direction === "backward" ? EditorSelection.single(to, from) : EditorSelection.single(from, to);
      view.dispatch({ selection, scrollIntoView: true });
    },
    point(position) {
      const parent = view.dom.closest(".ide-source")?.getBoundingClientRect();
      const box = view.coordsAtPos(offsetAt(this.value, position));
      return box && parent ? { top: box.top - parent.top, left: box.left - parent.left } : null;
    },
  };
}

const syntax = syntaxHighlighting(HighlightStyle.define([
  { tag: [tags.keyword, tags.operatorKeyword], class: "ide-keyword" },
  { tag: [tags.string, tags.regexp], class: "ide-literal" },
  { tag: [tags.number, tags.typeName, tags.className], class: "ide-type" },
  { tag: [tags.comment, tags.meta], class: "ide-comment" },
  { tag: [tags.function(tags.variableName), tags.tagName], class: "ide-call" },
]));

const theme = EditorView.theme({
  "&": { height: "100%", fontSize: "14px", color: "var(--cody-text)", backgroundColor: "var(--ide-file-surface)" },
  ".cm-content": { caretColor: "var(--ide-file-accent)", padding: "7px 0" },
  ".cm-scroller": { fontFamily: "var(--cody-mono)", lineHeight: "23px", overflow: "auto" },
  ".cm-gutters": { background: "var(--ide-file-surface)", color: "var(--cody-text-muted)", border: "none" },
  ".cm-activeLine, .cm-activeLineGutter": { background: "color-mix(in srgb, var(--ide-file-accent) 9%, transparent)" },
  ".cm-cursor": { borderLeftColor: "var(--ide-file-accent)" },
  "&.cm-focused .cm-selectionBackground, .cm-selectionBackground, .cm-content ::selection": {
    backgroundColor: "color-mix(in srgb, var(--ide-file-accent) 28%, transparent) !important",
  },
  ".cm-matchingBracket": { outline: "1px solid var(--ide-file-accent)" },
  "&.cm-focused": { outline: "none" },
});

function syncEditor(view: EditorView, value: string) {
  const previous = view.state.doc.toString();
  if (previous === value) return;
  let from = 0, tail = 0;
  const length = Math.min(previous.length, value.length);
  while (from < length && value[from] === previous[from]) from++;
  while (tail < length - from && value.at(-1 - tail) === previous.at(-1 - tail)) tail++;
  view.dispatch({
    changes: { from, to: previous.length - tail, insert: value.slice(from, value.length - tail) },
    annotations: Transaction.addToHistory.of(false),
  });
}

function editorEvents(latest: RefObject<EditorProps>, activate: () => void) {
  const mouse = (event: MouseEvent, view: EditorView) => {
    if (!latest.current.lsp) return;
    const pos = view.posAtCoords({ x: event.clientX, y: event.clientY });
    latest.current.onPoint(pos === null ? undefined : positionAt(view.state.doc.toString(), pos), event);
  };
  return EditorView.domEventHandlers({
    focus: activate,
    blur: () => latest.current.onBlur(),
    mousemove: mouse, click: mouse, mouseleave: () => latest.current.onLeave(),
    beforeinput: e => { latest.current.onType(e.isComposing ? null : e.data); },
  });
}

function monitor(latest: RefObject<EditorProps>, synchronizing: RefObject<boolean>, active: () => boolean, area: () => EditorControl) {
  return EditorView.updateListener.of(update => {
    if (synchronizing.current || !active()) return;
    if (update.docChanged) latest.current.onChange?.(update.state.doc.toString());
    if (update.selectionSet || update.docChanged) latest.current.onSelection(area());
  });
}

function useEditor(props: EditorProps, secondary: boolean) {
  const host = useRef<HTMLDivElement>(null);
  const current = useRef<EditorView | null>(null);
  const primary = useRef<EditorControl | null>(null);
  const assigned = useRef(props.control);
  const syncing = useRef(false);
  const latest = useRef(props);
  latest.current = props;
  const [slots] = useState(() => ({
    vim: new Compartment(), map: new Compartment(), read: new Compartment(),
    complete: new Compartment(), diagnostics: new Compartment(),
  }));
  const [error, setError] = useState("");
  useLayoutEffect(() => {
    const { path, value } = latest.current;
    const active = () => latest.current.control.current === area;
    const activate = () => {
      latest.current.control.current = area;
      latest.current.onSelection(area);
    };
    const view = new EditorView({
      parent: host.current!,
      doc: value,
      extensions: [
        slots.vim.of([]), slots.map.of([]), slots.complete.of([]), slots.read.of([]), slots.diagnostics.of([]),
        EditorView.scrollMargins.of(() => ({ top: host.current?.previousElementSibling?.classList.contains("ide-scopes")
          ? (host.current.previousElementSibling as HTMLElement).offsetHeight : 0 })),
        EditorView.contentAttributes.of({ spellcheck: "false" }),
        keymap.of([indentWithTab, { key: "Mod-d", run: selectNextOccurrence }]), basicSetup, syntax, theme, editorEvents(latest, activate),
        monitor(latest, syncing, active, () => area),
      ],
    });
    const area = controller(view);
    current.current = view;
    if (!secondary) {
      primary.current = area;
      activate();
      if (!latest.current.readOnly) view.focus();
    }
    const language = LanguageDescription.matchFilename(languages, path.split("/").at(-1)!);
    language?.load().then(extension => {
      if (view === current.current) view.dispatch({ effects: StateEffect.appendConfig.of(extension) });
    }).catch(() => setError("Could not load syntax highlighting."));
    return () => {
      if (active()) latest.current.control.current = null;
      current.current = null;
      view.destroy();
    };
  }, [slots, secondary]);

  useLayoutEffect(() => {
    if (!secondary && (!props.control.current || assigned.current !== props.control)) {
      assigned.current = props.control;
      props.control.current = primary.current;
    }
    syncing.current = true;
    try { syncEditor(current.current!, props.value); } finally { syncing.current = false; }
  }, [props.value, props.options.split, props.control, secondary]);
  useLayoutEffect(() => {
    current.current!.dispatch({ effects: [
      slots.read.reconfigure([EditorState.readOnly.of(props.readOnly), EditorView.editable.of(!props.readOnly), EditorView.contentAttributes.of({ tabindex: "0", "aria-label": props.label })]),
      slots.complete.reconfigure(props.lsp ? autocompletion({ override: [] }) : []),
      slots.diagnostics.reconfigure(lineNumbers({ formatNumber: n =>
        (props.bookmarks?.has(n - 1) ? "◆ " : "") + (props.problems.has(n - 1) ? "● " : "") + n })),
    ] });
  }, [props.label, props.readOnly, props.lsp, props.problems, props.bookmarks, slots]);
  useLayoutEffect(() => {
    const view = current.current!;
    let live = true;
    const set = (slot: Compartment, value: Extension) => {
      if (live) view.dispatch({ effects: slot.reconfigure(value) });
    };
    setError("");
    if (props.options.vim) import("@replit/codemirror-vim").then(({ vim }) => set(slots.vim, vim()))
      .catch(() => setError("Vim could not load."));
    else set(slots.vim, []);
    return () => { live = false; };
  }, [props.options.vim, slots]);
  useLayoutEffect(() => {
    const view = current.current!;
    const set = (value: Extension) => view.dispatch({ effects: slots.map.reconfigure(value) });
    if (!props.options.map || secondary) { set([]); return; }
    let live = true;
    let stop: (() => void) | undefined;
    import("@replit/codemirror-minimap").then(({ showMinimap }) => {
      if (!live) return;
      const refresh = () => set(showMinimap.of({
        create: () => ({ dom: document.createElement("div") }), displayText: props.options.mapText ? "characters" : "blocks", showOverlay: "always",
        gutters: mapGutters(props.problems, props.bookmarks),
      }));
      refresh();
      stop = observeMapTheme(refresh);
    }).catch(() => { if (live) setError("Minimap could not load."); });
    return () => { live = false; stop?.(); };
  }, [props.options.map, props.options.mapText, props.problems, props.bookmarks, secondary, slots]);
  return { host, error, scopes: useStickyScopes(current, !!props.options.sticky) };
}

function Pane(props: EditorProps & { secondary?: boolean }) {
  const { host, error, scopes } = useEditor(props, !!props.secondary);
  return <div className="ide-rich" onKeyDownCapture={props.onKey} onKeyDown={event => event.stopPropagation()}>
    {error && <span role="alert">{error}</span>}
    {scopes.rows.length > 0 && <div className="ide-scopes" role="navigation" aria-label="Enclosing declarations">
      {scopes.rows.map(row => <button type="button" key={row.number} title={"Go to line " + row.number}
        onClick={() => scopes.jump(row)}><span>{row.number}</span>{row.title}</button>)}
    </div>}
    <div ref={host} className="ide-cm-mount"/>
  </div>;
}

export function AdvancedEditor(props: EditorProps) {
  return <div className="ide-split-code">
    <Pane {...props}/>
    {props.options.split && <EditorDivider/>}
    {props.options.split && <Pane {...props} label={props.label + " (split)"} secondary/>}
  </div>;
}
