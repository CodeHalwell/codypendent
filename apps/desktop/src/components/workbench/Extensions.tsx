import { useBindings } from "./keyBindings.js";
import { useState } from "react";
import { FilePlus2, PanelsTopLeft, SlidersHorizontal } from "lucide-react";
import { ExtensionEditor, type EditorStart } from "./ExtensionEditor.js";
import { newExtension } from "./ExtensionBuilder.js";
import { example, extensionCommands, saveExtensions, useExtensions, type Extension, type Library } from "./extensionLibrary.js";

export function Extensions() {
  const library = useExtensions();
  const [editor, setEditor] = useState<EditorStart>();
  const [error, setError] = useState("");
  const bindings = useBindings();

  const save = (next: Library) => {
    try { saveExtensions(next, library, Object.values(bindings)); setError(""); return true; }
    catch (e) { setError((e as Error).message); return false; }
  };
  const edit = (mode: EditorStart["mode"], source?: Extension) => {
    setError("");
    setEditor({ mode, source, initial: library });
  };
  const themes = library.installed.filter(x => x.enabled && x.extension.theme);
  return <section className="wb-extensions" aria-label="Local extensions">
    <h3>Extensions</h3>
    <p>Build local panels, themes and slash commands without scripts. Prompts open as drafts.</p>
    {themes.length > 0 && <label>Theme<select value={library.theme ?? ""} onChange={e => save({ ...library, theme: e.target.value || null })}>
      <option value="">Default</option>{themes.map(({ extension: m }) => <option key={m.id} value={m.id}>{m.title}</option>)}
    </select></label>}
    {library.installed.map(({ extension: m, enabled }) => <article key={m.id} className="wb-package">
      <label><input type="checkbox" checked={enabled} onChange={() => save({ ...library,
        installed: library.installed.map(item => item.extension.id === m.id ? { ...item, enabled: !enabled } : item) })} />{m.title}</label>
      <p>{m.description}</p>
      {m.commands.map(cmd => <div key={cmd.name}><code>/{m.id}:{cmd.name}</code> <kbd>{cmd.shortcut}</kbd></div>)}
      <div className="wb-actions">
        <button type="button" disabled={!!editor} onClick={() => edit("builder", m)}>Customise</button>
        <button type="button" disabled={!!editor} onClick={() => edit("builder", newExtension(library, m))}>Duplicate</button>
        <button type="button" disabled={!!editor} onClick={() => edit("json", m)}>Edit JSON</button>
        <button type="button" disabled={!!editor} onClick={() => save({ ...library, installed: library.installed.filter(x => x.extension.id !== m.id) })}>Uninstall</button>
      </div>
    </article>)}
    {editor ? <ExtensionEditor library={library} start={editor} close={() => setEditor(undefined)}/> : <div className="wb-actions">
      <button type="button" onClick={() => edit("builder")}><SlidersHorizontal size={14}/>Build extension</button>
      <button type="button" onClick={() => edit("json", example)}><PanelsTopLeft size={14} />Review desk example</button>
      <button type="button" onClick={() => edit("json")}><FilePlus2 size={14} />Add extension</button>
    </div>}
    {error && <p role="alert">{error}</p>}
  </section>;
}

export function ExtensionPanel({ mod, repository, run }: { mod: Extension; repository: string | null; run: (slash: string) => void }) {
  const key = JSON.stringify(["codypendent.checklist", mod.id, repository, mod.panel?.checklist]);
  const [checked, setChecked] = useState<number[]>(() => {
    try { const list = JSON.parse(localStorage.getItem(key) ?? "[]"); return Array.isArray(list) ? list : []; }
    catch { return []; }
  });
  const actions = extensionCommands({ installed: [{ extension: mod, enabled: true }], theme: null });
  return <section className="wb-mods wb-custom">
    <p>{mod.panel?.description}</p>
    {mod.panel?.checklist?.map((item, i) => <label key={i}><input type="checkbox" checked={checked.includes(i)} onChange={() => {
      const next = checked.includes(i) ? checked.filter(n => n !== i) : [...checked, i];
      setChecked(next);
      try { localStorage.setItem(key, JSON.stringify(next)); } catch { /* Session only. */ }
    }} />{item}</label>)}
    {actions.map(cmd => <button key={cmd.name} type="button" onClick={() => run(cmd.slash)}>
      <strong>{cmd.title}</strong><code>{cmd.slash}</code><kbd>{cmd.shortcut}</kbd>
    </button>)}
  </section>;
}
