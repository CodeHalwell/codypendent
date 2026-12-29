import { useState, type DragEvent } from "react";
import { Trash2 } from "lucide-react";
import type { DesktopLayout } from "./useDesktopLayout.js";
import { defaults, parseMod, tools, type Mod, type Pane, type Tool } from "./preferences.js";
import "./layouts.css";

const layoutKey = "codypendent.saved-layouts.v1";
const agentKey = "codypendent.desktop.agentWidth";
const terminalKey = "codypendent.desktop.terminalHeight";
const sizeKeys = [agentKey, terminalKey, "codypendent.desktop.narrowHeight"];
type Dimensions = Record<string, number>;
interface Layout { name: string; mod: Mod; pane: Tool; explorer: boolean; sizes: Dimensions }
const preset = (name: string, pane: Tool, width: number, extra: Tool[], dock: Mod["dock"] = "right"): Layout => ({
  name, pane, explorer: true, sizes: { [agentKey]: width, [terminalKey]: 32 },
  mod: { ...defaults, dock, pinned: [...new Set<Tool>(["files", ...extra, ...defaults.pinned])] },
});
const presets = [
  preset("Coding", "files", 26, ["search", "pins"]),
  preset("Review", "changes", 31, ["changes", "tests", "search"]),
  preset("Debugging", "debug", 35, ["debug", "tests"], "bottom"),
  preset("Agents", "agents", 42, ["agents", "pins"]),
];

function restore(): Layout[] {
  try {
    const data = JSON.parse(localStorage.getItem(layoutKey) || "[]");
    if (!Array.isArray(data)) return [];
    return data.filter(item => typeof item?.name === "string" && item.name.length <= 42
      && tools.includes(item.pane) && typeof item.explorer === "boolean" && item.sizes && typeof item.sizes === "object")
      .slice(0,20).map(item => ({ ...item, mod: parseMod(JSON.stringify(item.mod)) }));
  } catch { return []; }
}

function dimensions() {
  const sizes: Dimensions = {};
  for (const key of sizeKeys) {
    const value = Number(localStorage.getItem(key));
    if (value >= 18 && value <= 75) sizes[key] = value;
  }
  return sizes;
}

export function Layouts({ mod, desktop, pane, update, open }: {
  mod: Mod; desktop?: DesktopLayout; pane: Tool; update: (patch: Partial<Mod>) => void; open: (next: Pane) => void;
}) {
  const [items, set] = useState(restore);
  const [name, change] = useState("");
  const [error, fail] = useState("");
  function save(next: Layout[]) {
    try {
      localStorage.setItem(layoutKey, JSON.stringify(next));
      set(next); fail(""); change("");
    } catch { fail("Storage is unavailable. The layout was not saved."); }
  }
  function add() {
    const title = name.trim();
    if ([...presets,...items].some(i => i.name.toLowerCase() === title.toLowerCase())) {
      fail("Choose another name or remove the existing layout."); return;
    }
    try {
      save([...items, { name: title, mod, pane, explorer: desktop?.explorer ?? true, sizes: dimensions() }]);
    } catch { fail("Could not read the layout settings."); }
  }
  function apply(layout: Layout) {
    update(layout.mod);
    open(layout.pane);
    desktop?.setExplorer(layout.explorer);
    window.dispatchEvent(new CustomEvent("cody-layout-sizes", { detail: layout.sizes }));
  }
  return <>
    <h3>Workspaces</h3>
    <p>Restore a layout or save the current one with its toolbar, sizes, colours and last tool. Drag toolbar icons to reorder them. Drag the Agent heading to move the pane.</p>
    <div className="studio-row">{presets.map(p => <button key={p.name} onClick={() => apply(p)}>{p.name}</button>)}</div>
    {items.map(item => <div key={item.name} className="studio-row">
      <button onClick={() => apply(item)}>{item.name}</button>
      <button aria-label={"Remove layout " + item.name} onClick={() => save(items.filter(i => i !== item))}><Trash2 size={13}/></button>
    </div>)}
    <div className="studio-row">
      <input aria-label="Layout name" placeholder="Name this workspace" value={name} maxLength={42}
        onChange={e => change(e.target.value)}/>
      <button disabled={!name.trim() || items.length >= 20} onClick={add}>Save layout</button>
    </div>
    {error && <span role="alert">{error}</span>}
  </>;
}

const marker = "application/x-codypendent-tool";
export function toolDrag(name: string, mod: Mod, update: (patch: Partial<Mod>) => void) {
  return {
    draggable: name !== "mods",
    onDragStart(e: DragEvent) {
      e.dataTransfer.setData(marker, name);
      e.dataTransfer.effectAllowed = "move";
    },
    onDragOver(e: DragEvent) {
      if (e.dataTransfer.types.includes(marker)) e.preventDefault();
    },
    onDrop(e: DragEvent) {
      const item = e.dataTransfer.getData(marker) as Tool;
      const i = name === "mods" ? mod.pinned.length : mod.pinned.indexOf(name as Tool);
      if (!mod.pinned.includes(item) || i < 0) return;
      e.preventDefault();
      const next = mod.pinned.filter(t => t !== item);
      next.splice(i, 0, item);
      update({ pinned: next });
    },
  };
}
export function AgentDrop({ update, finish }: { update: (patch: Partial<Mod>) => void; finish: () => void }) {
  return <div className="dock-options">
    {(["right", "bottom"] as const).map(dock => <div key={dock} onDragOver={e => e.preventDefault()}
      onDrop={e => { e.preventDefault(); update({ dock }); finish(); }}>
      Dock {dock === "right" ? "right" : "below"}
    </div>)}
  </div>;
}
