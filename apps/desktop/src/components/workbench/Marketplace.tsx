import { useBindings } from "./keyBindings.js";
import { useState } from "react";
import { Boxes, Download, ListChecks, Palette, Search, SquareTerminal } from "lucide-react";
import type { ToolProps } from "./developerTools.js";
import { saveExtensions, useExtensions, type Extension, type Library } from "./extensionLibrary.js";
import { catalog } from "./marketCatalog.js";
import "./marketplace.css";

const filters = ["All", "Panels", "Commands", "Themes", "Installed"] as const;
type Filter = typeof filters[number];

function matches(mod: Extension, filter: Filter, query: string, library: Library) {
  const text = [mod.title, mod.id, mod.description, ...mod.commands.map(c => c.title + " /" + mod.id + ":" + c.name)].join(" ").toLowerCase();
  if (!query.trim().toLowerCase().split(/\s+/).every(word => text.includes(word))) return false;
  switch (filter) {
    case "All": return true;
    case "Commands": return mod.commands.length > 0;
    case "Themes": return !!mod.theme;
    case "Panels": return !!mod.panel;
    case "Installed": return library.installed.some(item => item.extension.id === mod.id);
  }
}

function Actions({ mod, library }: { mod: Extension; library: Library }) {
  const [error, setError] = useState("");
  const bindings = useBindings();
  const { installed, theme } = library;
  const item = installed.find(entry => entry.extension.id === mod.id);
  function save(next: Library) {
    try {
      saveExtensions(next, library, Object.values(bindings));
      setError("");
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }
  if (item && JSON.stringify(item.extension) !== JSON.stringify(mod)) {
    return <p>A local extension uses this ID. Manage it in Mods.</p>;
  }
  return <>
    <div className="market-actions">
      {!item ? <button className="market-install" type="button" onClick={() =>
        save({ theme, installed: [...installed, { extension: mod, enabled: true }] })}>
        <Download size={13}/>Install
      </button> : <>
        {item.enabled && mod.theme && <button type="button" aria-pressed={theme === mod.id}
          onClick={() => save({ installed, theme: theme === mod.id ? null : mod.id })}>
          {theme === mod.id ? "Restore default" : "Apply theme"}
        </button>}
        <button type="button" onClick={() => save({ theme, installed: installed.map(x => x === item ? { ...x, enabled: !x.enabled } : x) })}>
          {item.enabled ? "Disable" : "Enable"}
        </button>
        <button type="button" onClick={() => save({ theme, installed: installed.filter(x => x !== item) })}>Uninstall</button>
      </>}
    </div>
    {error && <p role="alert">{error}</p>}
  </>;
}

function Bundle({ mod, library }: { mod: Extension; library: Library }) {
  const custom = !catalog.some(bundle => JSON.stringify(bundle) === JSON.stringify(mod));
  const Icon = mod.theme ? Palette : mod.panel ? ListChecks : SquareTerminal;
  return <article aria-label={mod.title}>
    <header>
      <Icon size={17}/><strong>{mod.title}</strong>{custom && <small>Local</small>}
      {mod.theme && <span className="market-palette" aria-label="Light and dark palette">
        {[mod.theme.light, mod.theme.dark, ...mod.theme.canvas ?? []].map((colour, index) =>
          <i key={index} title={colour} style={{ backgroundColor: colour }}/>)}
      </span>}
    </header>
    <p>{mod.description}</p>
    {(mod.commands.length > 0 || mod.panel) && <details>
      <summary>{mod.panel && "Panel · "}{mod.commands.length} commands</summary>
      {mod.panel && <><p>{mod.panel.description}</p><ul>{mod.panel.checklist?.map((line, i) => <li key={i}>{line}</li>)}</ul></>}
      {mod.commands.map(cmd => <div key={cmd.name}>
        <code>/{mod.id}:{cmd.name}</code> {cmd.title}
        {cmd.shortcut && <kbd>{cmd.shortcut}</kbd>}
        {cmd.prompt ? <p>{cmd.prompt}</p> : <p>Opens {cmd.pane}</p>}
      </div>)}
    </details>}
    <Actions mod={mod} library={library}/>
  </article>;
}

export function Marketplace(_props: ToolProps) {
  const library = useExtensions();
  const [query, edit] = useState("");
  const [filter, choose] = useState<Filter>("All");
  const collection = filter === "Installed" ? library.installed.map(item => item.extension) : catalog;
  const visible = collection.filter(mod => matches(mod, filter, query, library));
  return <section className="marketplace" aria-label="Extension marketplace">
    <header><Boxes size={17}/><strong>Extension marketplace</strong></header>
    <p>Offline catalog by Codypendent. Installed includes local extensions. Build or edit yours in Mods.</p>
    <label><Search size={14}/><input type="search" aria-label="Search extensions" value={query} onChange={e => edit(e.target.value)} placeholder="Find extensions or slash commands"/></label>
    <div className="market-actions">
      {filters.map(name => <button key={name} type="button" aria-pressed={filter === name} onClick={() => choose(name)}>{name}</button>)}
    </div>
    {!visible.length && <p role="status">No matching extensions.</p>}
    <div className="market-grid">{visible.map(mod => <Bundle key={mod.id} mod={mod} library={library}/>)}</div>
  </section>;
}
