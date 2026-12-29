import { useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Check, ChevronRight, Download, Search, X } from "lucide-react";
import { useFocusTrap } from "../../useFocusTrap.js";
import { parseMod, readMod, cats, accents } from "./preferences.js";
import { readEditorSettings } from "./useEditorPreferences.js";
import "./studioSettings.css";

const fields = {
  direct: "Open files for editing",
  advanced: "Advanced editor",
  map: "Minimap",
  mapText: "Minimap characters",
  sticky: "Sticky scrolling",
  vim: "Vim keybindings",
};
type Editor = ReturnType<typeof readEditorSettings>;
type Control = keyof typeof fields;
type Mode = "light" | "dark" | "system";
type Profile = { editor: Partial<Editor>; appearance?: Mode; layout?: ReturnType<typeof parseMod> };
const keys = Object.keys(fields) as Control[];
const destinations = [
  ["pane:keymap", "Keyboard shortcuts"], ["pane:mods", "Mods, themes and saved layouts"],
  ["view:models", "Models and providers"], ["appearance:app-icon", "Application icon"],
  ["pane:market", "Extension marketplace"], ["pane:updates", "Software updates"],
];
const editorKey = "codypendent.editor";

function readProfile(data: { editor?:Partial<Editor>; appearance?:Mode; layout?:unknown }):Profile {
  const editor: Partial<Editor> = {};
  for (const key of keys) {
    const value = data.editor?.[key];
    if (typeof value !== "boolean") throw Error("Incomplete editor settings.");
    editor[key] = value;
  }
  if (!data.appearance || !["light", "dark", "system"].includes(data.appearance)) throw Error("Invalid appearance.");
  return { editor, appearance: data.appearance, layout: parseMod(JSON.stringify(data.layout)) };
}

export function importPreferences(source: string): Profile {
  if (source.length > 131072) throw Error("Choose a smaller settings file.");
  const data = JSON.parse(source);
  if (!data || Array.isArray(data) || typeof data !== "object") throw Error("Expected a settings object.");
  const editor: Partial<Editor> = {};
  if (data.codypendent === 1) {
    return readProfile(data);
  }
  const values = {
    map: data["editor.minimap.enabled"] ?? data.minimap?.show,
    mapText: data["editor.minimap.renderCharacters"],
    sticky: data["editor.stickyScroll.enabled"] ?? data.sticky_scroll?.enabled,
    vim: data.vim_mode,
  };
  for (const [key, value] of Object.entries(values)) {
    if (typeof value === "boolean") editor[key as Control] = value;
  }
  if (data.minimap?.show === "never") editor.map = false;
  if (data.minimap?.show === "always") editor.map = true;
  if (!Object.keys(editor).length) throw Error("No compatible editor preferences found.");
  editor.advanced = true;
  return { editor };
}

function exportProfile(profile: Profile) {
  const object = { codypendent: 1, ...profile };
  const url = URL.createObjectURL(new Blob([JSON.stringify(object, null, 2)], { type: "application/json" }));
  const link = document.createElement("a");
  link.download = "codypendent-settings.json";
  link.href = url;
  link.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

function Profiles({ save, profile }: { save: (patch: Profile) => void; profile: Profile }) {
  const [imported, preview] = useState<Profile>();
  const [error, fail] = useState("");
  async function read(file?: File) {
    if (!file) return;
    fail(""); preview(undefined);
    try {
      if (file.size > 131072) throw Error("Choose a settings file up to 128 KiB.");
      preview(importPreferences(await file.text()));
    } catch (e) { fail(String(e)); }
  }
  return <section className="profile-settings">
    <h3>Share settings</h3>
    <p>Transfer appearance, layout and editor preferences. Accounts, credentials, models and project data stay on this machine.</p>
    <button type="button" onClick={() => exportProfile(profile)}><Download size={14}/> Export settings</button>
    <label>Import Codypendent, VS Code or Zed settings from JSON
      <input aria-label="Import settings" type="file" accept=".json,application/json" onChange={e => {
        void read(e.target.files?.[0]); e.target.value = "";
      }}/>
    </label>
    {error && <p role="alert">{error}</p>}
    {imported && <>
      {imported.layout && <p>{imported.appearance} · {imported.layout.accent} · {imported.layout.dock} dock</p>}
      {keys.filter(k => imported.editor[k] != null).map(k => <p key={k}>{fields[k]} · {imported.editor[k] ? "On" : "Off"}</p>)}
      <button type="button" onClick={() => {save(imported); preview(undefined);}}><Check size={14}/> Apply shown preferences</button>
    </>}
  </section>;
}

interface SettingsProps {
  close: () => void; run: (id: string) => void; appearance: Mode; setAppearance: (mode: Mode) => void;
}

export function StudioSettings({ close, run, appearance, setAppearance }: SettingsProps) {
  const [query, search] = useState("");
  const [editor, set] = useState(readEditorSettings);
  const [error, fail] = useState("");
  const [mod, update] = useState(readMod);
  const dialog = useRef<HTMLDivElement>(null);
  const input = useRef<HTMLInputElement>(null);
  useFocusTrap(dialog, { active: true, initialFocus: input, onEscape: close });
  function save(patch: Profile) {
    const next = { ...editor, ...patch.editor };
    try {
      const items = [[editorKey, JSON.stringify(next)]];
      if (patch.layout) items.push(["codypendent.workbench.v1", JSON.stringify(patch.layout)]);
      for (const [key, value] of items) {
        localStorage.setItem(key, value);
        window.dispatchEvent(new StorageEvent("storage", { key, newValue: value }));
      }
      if (patch.layout) update(patch.layout);
      if (patch.appearance) setAppearance(patch.appearance);
      set(next); fail("");
    } catch { fail("Cannot save settings on this device."); }
  }
  const match = (name: string) => name.toLowerCase().includes(query.trim().toLowerCase());
  const rows = keys.filter(key => match("Editor " + fields[key]));
  const links = destinations.filter(([,name]) => match(name));
  const style = match("Appearance theme colour accent light dark system");
  const transfer = match("Share settings import export preferences VS Code Zed");
  return createPortal(<div className="quick-overlay">
    <div className="quick-open studio-settings" ref={dialog} role="dialog" aria-modal="true" aria-label="Studio settings">
      <div className="quick-query"><Search size={16}/><input ref={input} placeholder="Search settings" aria-label="Search settings" value={query} onChange={e=>search(e.target.value)}/>
        <button type="button" aria-label="Close settings" onClick={close}><X size={16}/></button></div>
      {error && <p role="alert">{error}</p>}
      <div className="settings-scroll">
        {style && <section><h3>Appearance</h3>
          <label>Theme<select value={appearance} onChange={e =>setAppearance(e.target.value as Mode)}>
            <option value="system">System</option><option value="dark">Dark</option><option value="light">Light</option>
          </select></label>
          <label>Accent<select value={mod.accent} onChange={e=>save({editor:{},layout:{...mod,accent:e.target.value as typeof mod.accent}})}>
            {[...cats,...accents].map(value=><option key={value}>{value}</option>)}
          </select></label>
        </section>}
        {!!rows.length && <section><h3>Editor</h3>
          {rows.map(key => <label key={key}>{fields[key]}<input type="checkbox" checked={!!editor[key]}
            onChange={e => save({ editor: editorChange(key, e.target.checked) })}/></label>)}
        </section>}
        {!!links.length && <section><h3>Workspace</h3>
          {links.map(([id,title])=><button type="button" key={id} onClick={()=>{close();run(id);}}>{title}<ChevronRight size={14}/></button>)}
        </section>}
        {transfer && <Profiles save={save} profile={{ editor, appearance, layout:mod }}/>}
        {!style && !transfer && !rows.length && !links.length && <p>No matching preferences.</p>}
      </div>
    </div>
  </div>, document.body);
}

function editorChange(key:Control, enabled:boolean):Partial<Editor> {
  if (!enabled || key==="direct" || key==="advanced") return { [key]: enabled };
  return { [key]:true, advanced:true, ...(key==="mapText" && { map:true }) };
}
