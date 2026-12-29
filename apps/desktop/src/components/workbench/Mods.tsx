import { Layouts } from "./Layouts.js";
import type { DesktopLayout } from "./useDesktopLayout.js";
import { AppIconSetting } from "../AppIcon.js";
import { Extensions } from "./Extensions.js";
import { useState } from "react";
import { ArrowUp, Check, RotateCcw } from "lucide-react";
import { accents, cats, defaults, parseMod, tools, type Mod, type Tool, type Pane } from "./preferences.js";

interface Props {
  mod: Mod;
  update: (patch: Partial<Mod>) => void;
  onPlugins: () => void;
  desktop?: DesktopLayout;
  previous?: Tool;
  open?: (next: Pane) => void;
}

function Transfer({ mod, update }: Pick<Props, "mod" | "update">) {
  const [text, setText] = useState("");
  const [notice, setNotice] = useState("");
  const apply = () => {
    try { update(parseMod(text)); setNotice("Mod applied."); }
    catch { setNotice("Invalid mod. Paste a complete Codypendent v1 layout."); }
  };
  return <details className="wb-transfer">
    <summary>Import or export a mod</summary>
    <p>Generate a layout to copy, or paste a shared layout here.</p>
    <textarea aria-label="Mod JSON" spellCheck={false} maxLength={4096} value={text}
      onChange={event => { setText(event.target.value); setNotice(""); }} onFocus={e => e.target.select()} />
    <div className="wb-actions">
      <button type="button" onClick={() => { setText(JSON.stringify(mod, null, 2)); setNotice("Select the text to copy it."); }}>Export JSON</button>
      <button type="button" onClick={apply} disabled={!text}>Apply mod</button>
    </div>
    <span role="status">{notice}</span>
  </details>;
}

export function Mods({ mod, update, onPlugins, desktop, previous = "files", open }: Props) {
  const toggle = (tool: Tool) => update({ pinned: mod.pinned.includes(tool)
    ? mod.pinned.filter(t => t !== tool) : [...mod.pinned, tool] });
  const move = (tool: Tool, index: number) => {
    const pinned = [...mod.pinned];
    pinned.splice(index, 1);
    pinned.splice(index - 1, 0, tool);
    update({ pinned });
  };
  return <section className="wb-mods" aria-label="Workspace mods">
    <h3>Appearance</h3>
    <AppIconSetting />
    <div className="wb-swatches">{accents.map(accent =>
      <button type="button" key={accent} data-accent={accent} aria-label={accent}
        aria-pressed={mod.accent === accent} onClick={() => update({ accent })}>
        <span>{mod.accent === accent && <Check size={14} />}</span>{accent}
      </button>)}</div>
    <h3>Terminal Cat themes</h3>
    <p>Theme colours follow light and dark mode. The app icon is a separate choice.</p>
    <div className="wb-swatches cat-themes">{cats.map(accent =>
      <button type="button" key={accent} data-accent={accent} aria-label={accent + " theme"}
        aria-pressed={mod.accent === accent} onClick={() => update({ accent })}>
        <img alt="" src={"/icons/" + accent + ".png"}/>{accent}
      </button>)}</div>
    <label>Compact header<input type="checkbox" checked={mod.compact} onChange={() => update({ compact: !mod.compact })} /></label>
    <label>Monospace interface<input type="checkbox" checked={mod.mono} onChange={() => update({ mono: !mod.mono })} /></label>
    <label>Panel position<select value={mod.dock} onChange={e => update({ dock: e.target.value as Mod["dock"] })}>
      <option value="right">Right</option><option value="bottom">Bottom</option>
    </select></label>
    {open && <Layouts mod={mod} update={update} desktop={desktop} pane={previous} open={open}/>}
    <Extensions />
    <h3>Toolbar</h3>
    <p>Unpinned tools stay in the command palette.</p>
    {[...mod.pinned, ...tools.filter(t => !mod.pinned.includes(t))].map((tool, index) =>
      <div className="wb-pinned" key={tool}>
        <label><input type="checkbox" checked={mod.pinned.includes(tool)} onChange={() => toggle(tool)} />{tool}</label>
        <button type="button" aria-label={"Move " + tool + " up"} disabled={!index || index >= mod.pinned.length}
          onClick={() => move(tool, index)}><ArrowUp size={14} /></button>
      </div>)}
    <Transfer mod={mod} update={update} />
    <div className="wb-actions">
      <button type="button" onClick={onPlugins}>Manage plugins</button>
      <button type="button" onClick={() => update(defaults)}><RotateCcw size={13} />Reset layout</button>
    </div>
  </section>;
}
