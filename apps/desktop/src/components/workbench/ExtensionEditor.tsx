import { useEffect, useRef, useState } from "react";
import { Download } from "lucide-react";
import { useBindings } from "./keyBindings.js";
import { ExtensionBuilder, ExtensionPreview, newExtension } from "./ExtensionBuilder.js";
import { parseExtension, saveExtensions, type Extension, type Library } from "./extensionLibrary.js";

export interface EditorStart { mode: "builder" | "json"; source?: Extension; initial: Library }
interface Props { start: EditorStart; library: Library; close: () => void }

type Draft = { mode: "builder"; value: Extension } | { mode: "json"; text: string };
const message = (error: unknown) => error instanceof Error ? error.message : String(error);

function serialise(mod: Extension) {
  const readable = JSON.stringify(mod, null, 2);
  return new TextEncoder().encode(readable).length <= 32768 ? readable : JSON.stringify(mod);
}

function validate(text: string) {
  if (!text.trim()) return {};
  try { return { mod: parseExtension(text) }; }
  catch (error) { return { error: message(error) }; }
}

function Fields({ draft, update, warn }: {
  draft: Draft; update: (draft: Draft) => void; warn: (message: string) => void;
}) {
  const generation = useRef(0);
  useEffect(() => () => { generation.current++; }, []);
  const input = useRef<HTMLTextAreaElement>(null);
  if (draft.mode === "builder") return <ExtensionBuilder mod={draft.value} update={value => {
    generation.current++;
    update({ mode: "builder", value });
  }}/>;
  return <div className="wb-transfer">
    <input type="file" accept="application/json,.json" aria-label="Read extension file" onChange={async e => {
      const file = e.currentTarget.files?.[0];
      const id = ++generation.current;
      e.currentTarget.value = "";
      if (!file) return;
      if (file.size > 32768) return warn("A mod can be up to 32 KB.");
      try {
        const text = await file.text();
        if (id === generation.current) update({ mode: "json", text });
      } catch { if (id === generation.current) warn("Could not read this file."); }
    }}/>
    <textarea ref={input} aria-label="Extension JSON" value={draft.text} spellCheck={false} maxLength={32768}
      placeholder="Paste a mod manifest" onChange={e => { generation.current++; update({ mode: "json", text: e.target.value }); }}/>
    <button type="button" disabled={!draft.text} onClick={() => { input.current?.focus(); input.current?.select(); }}>Select JSON to copy</button>
  </div>;
}

function replace(library: Library, initial: Library, mod: Extension, bindings: string[]) {
  const current = library.installed.find(item => item.extension.id === mod.id);
  const previous = initial.installed.find(item => item.extension.id === mod.id);
  if (JSON.stringify(previous?.extension) !== JSON.stringify(current?.extension)) {
    throw Error("This extension changed while editing. Copy your JSON, then reopen the current extension.");
  }
  const installed = current
    ? library.installed.map(item => item === current ? { ...item, extension: mod } : item)
    : [...library.installed, { extension: mod, enabled: true }];
  saveExtensions({ ...library, installed }, library, bindings);
}

export function ExtensionEditor({ start, library, close }: Props) {
  const [draft, edit] = useState<Draft>(() => start.mode === "builder"
    ? { mode: "builder", value: start.source ?? newExtension(library) }
    : { mode: "json", text: start.source ? serialise(start.source) : "" });
  const [error, warn] = useState("");
  const bindings = useBindings();
  const panel = useRef<HTMLElement>(null);
  useEffect(() => { panel.current?.scrollIntoView?.({ block: "nearest" }); }, []);
  const text = draft.mode === "builder" ? serialise(draft.value) : draft.text;
  const result = validate(text);
  const item = library.installed.find(row => row.extension.id === result.mod?.id);
  const update = (next: Draft) => { warn(""); edit(next); };
  function install() {
    if (!result.mod) return;
    try { replace(library, start.initial, result.mod, Object.values(bindings)); close(); }
    catch (error) { warn(message(error)); }
  }
  return <section ref={panel} className="mod-editor" aria-label="Extension editor">
    <div className="mod-command-bar">
      <button type="button" aria-pressed={draft.mode === "builder"} disabled={draft.mode === "builder" || !!result.error}
        onClick={() => update({ mode: "builder", value: result.mod ?? newExtension(library) })}>Visual editor</button>
      <button type="button" aria-pressed={draft.mode === "json"} disabled={draft.mode === "json"}
        onClick={() => update({ mode: "json", text })}>JSON</button>
    </div>
    <Fields key={draft.mode} draft={draft} update={update} warn={warn}/>
    {result.mod && <ExtensionPreview mod={result.mod}/>}
    {item && <p>Replaces {item.extension.title} in this library. {item.enabled ? "" : "It will stay disabled."}</p>}
    {start.source && result.mod && start.source.id !== result.mod.id && !item && <p>Changing the ID creates a new extension.</p>}
    {(error || result.error) && <p role="alert">{error || result.error}</p>}
    <div className="mod-command-bar mod-editor-footer">
      <button type="button" onClick={install} disabled={!result.mod}><Download size={14}/>{item ? "Replace extension" : "Install extension"}</button>
      <button type="button" onClick={close}>Cancel editing</button>
    </div>
  </section>;
}
