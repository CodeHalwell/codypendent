import { ListFilter } from "lucide-react";
import { useEffect, useId, useLayoutEffect, useRef, useState, type KeyboardEvent, type RefObject } from "react";
import type { EditorControl } from "./editorControl.js";
import { operations } from "./editorOperations.js";
import type { useEditorPreferences } from "./useEditorPreferences.js";
import "./editorCommands.css";

type Input = RefObject<EditorControl | null>;
type Settings = ReturnType<typeof useEditorPreferences>;

function CommandList({ input, editing, close }: { input: Input; editing: boolean; close: () => void }) {
  const id = useId();
  const [query, setQuery] = useState("");
  const [index, select] = useState(0);
  const [notice, notify] = useState("");
  const words = query.trim().toLowerCase().split(/\s+/);
  const choices = operations.filter(({ label, edit }) =>
    (!edit || editing) && words.every(word => label.toLowerCase().includes(word)));
  const active = choices[index] && id + "-" + index;
  useLayoutEffect(() => {
    if (active) document.getElementById(active)?.scrollIntoView({ block: "nearest" });
  }, [active, query]);
  function run(item: typeof operations[number]) {
    if (input.current?.execute?.(item.run)) close();
    else notify(item.label + " is unavailable here. Check the selection or file type.");
  }
  function key(event: KeyboardEvent) {
    if (event.nativeEvent.isComposing || !choices.length) return;
    if (event.key === "Enter" && choices[index]) run(choices[index]);
    else if (event.key === "ArrowDown") select((index + 1) % choices.length);
    else if (event.key === "ArrowUp") select((index + choices.length - 1) % choices.length);
    else return;
    event.preventDefault();
  }
  return <>
    <input type="text" role="combobox" autoFocus aria-label="Filter editor actions" aria-expanded="true"
      aria-controls={id} aria-activedescendant={active} autoComplete="off" placeholder="Find an editor action…"
      value={query} onKeyDown={key} onChange={e => { setQuery(e.target.value); select(0); notify(""); }}/>
    <div role="listbox" id={id} aria-label="Editor actions">
      {choices.map((item, i) => <button key={item.label} type="button" id={id + "-" + i} role="option"
        aria-label={item.label} aria-selected={index === i} tabIndex={-1} onMouseDown={e => e.preventDefault()}
        onClick={() => run(item)}>{item.label}<kbd>{item.shortcut}</kbd></button>)}
    </div>
    {(!choices.length || notice) && <p role="status">{notice || "No matching actions"}</p>}
    {!editing && <p>Read-only view</p>}
  </>;
}

function CommandPopup({ input, editing, settings, close }: {
  input: Input; editing: boolean; settings: Settings; close: () => void;
}) {
  const position = useRef<[number, number, EditorControl["selectionDirection"]] | null>(null);
  const panel = useRef<HTMLDivElement>(null);
  const { options, update } = settings;
  function enable() {
    const field = input.current;
    if (field) position.current = [field.selectionStart, field.selectionEnd, field.selectionDirection];
    update({ advanced: true });
  }
  useEffect(() => {
    if (!options.advanced || !position.current) return;
    input.current?.setSelectionRange(...position.current);
    position.current = null;
    panel.current?.querySelector("input")?.focus();
  }, [input, options.advanced]);
  return <div ref={panel} className="ide-options-menu ide-command-list" role="dialog" aria-label="Editor actions">
    {options.advanced ? <CommandList input={input} close={close} editing={editing}/> : <>
      <p>Use multiple cursors, fold code and edit entire lines.</p>
      <button autoFocus type="button" onClick={enable}>Enable advanced editor</button>
    </>}
  </div>;
}

export function useEditorCommands(input: Input, settings: Settings, editing: boolean) {
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const outside = (event: Event) => {
      if (!root.current?.contains(event.target as Node)) setOpen(false);
    };
    window.addEventListener("pointerdown", outside);
    return () => window.removeEventListener("pointerdown", outside);
  }, [open]);
  function close() {
    setOpen(false);
    input.current?.focus();
  }
  function key(event: KeyboardEvent) {
    if (event.key !== "F1" || event.nativeEvent.isComposing) return false;
    event.preventDefault();
    event.stopPropagation();
    setOpen(true);
    return true;
  }
  const toolbar = <div ref={root} className="ide-options" onKeyDown={e => {
    e.stopPropagation();
    if (e.key === "Tab") setOpen(false);
    if (e.key === "Escape" && open) { e.preventDefault(); close(); }
  }}>
    <button type="button" title="Editor actions (F1)" aria-label="Editor actions" aria-expanded={open}
      aria-haspopup="dialog" aria-keyshortcuts="F1" onClick={() => setOpen(!open)}><ListFilter size={16}/></button>
    {open && <CommandPopup input={input} settings={settings} editing={editing} close={close}/>}
  </div>;
  return { toolbar, key };
}
