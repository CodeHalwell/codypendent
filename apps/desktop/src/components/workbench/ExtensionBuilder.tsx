import { useState } from "react";
import { ChevronDown, ChevronUp, Plus, Trash2 } from "lucide-react";
import { extra, tools, type Pane } from "./preferences.js";
import { expandCommand, extensionCommands, type Extension, type ModAction, type Library, type Command } from "./extensionLibrary.js";
import reviewDesk from "./review-desk.json";
import "./extensionBuilder.css";

interface Props { mod: Extension; update: (next: Extension) => void }
type Theme = NonNullable<Extension["theme"]>;
type Panel = NonNullable<Extension["panel"]>;

function unique(base: string, taken: string[]) {
  let suffix = "";
  for (let i = 2; taken.includes(base + suffix); i++) suffix = "-" + i;
  return base + suffix;
}

export function newExtension(library: Library, source?: Extension): Extension {
  const id = unique(source ? source.id.slice(0, 22) + "-copy" : "my-tools", library.installed.map(item => item.extension.id));
  if (source) return {
    ...source, id, title: source.title.slice(0, 41) + " copy",
    panel: source.panel && { ...source.panel, title: source.panel.title.slice(0, 41) + " copy" },
    commands: source.commands.map(({ shortcut: _key, ...command }) => command),
  };
  return {
    version: 1, id, title: "My tools", description: "My local workflow.",
    commands: [{ name: "review", title: "Review files", prompt: "Review $ARGUMENTS and suggest improvements. Do not edit files." }],
  };
}

function CommandFields({ command, change }: { command: ModAction; change: (command: ModAction) => void }) {
  const isPane = command.pane !== undefined;
  const patch = (part: Partial<ModAction>) => change({ ...command, ...part });
  return <>
    <div className="mod-pair">
      <label>Command ID<input type="text" maxLength={31} value={command.name} onChange={e => patch({ name: e.target.value })}/></label>
      <label>Button label<input type="text" maxLength={72} value={command.title} onChange={e => patch({ title: e.target.value })}/></label>
    </div>
    <div className="mod-pair">
      <label>Action<select value={isPane ? "pane" : "prompt"} onChange={e => patch(e.target.value === "pane"
        ? { pane: "files", prompt: undefined } : { pane: undefined, prompt: "Review $ARGUMENTS" })}>
        <option value="prompt">Draft a prompt</option><option value="pane">Open a tool</option>
      </select></label>
      <label>Shortcut<select value={command.shortcut ?? ""} onChange={e => patch({ shortcut: e.target.value || undefined })}>
        <option value="">None</option>
        {Array.from("ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789", letter => <option key={letter} value={"Ctrl+Shift+" + letter}>Ctrl+Shift+{letter}</option>)}
      </select></label>
    </div>
    {isPane ? <label>Tool<select value={command.pane} onChange={e => patch({ pane: e.target.value as Pane })}>
      {[...tools, "mods"].map(tool => <option key={tool} value={tool}>{extra[tool as keyof typeof extra] ?? tool}</option>)}
    </select></label> : <>
      <label>Prompt template<textarea rows={3} maxLength={4096} value={command.prompt} onChange={e => patch({ prompt: e.target.value })}/></label>
      <small>Use <code>$ARGUMENTS</code> where the text after the slash command should go.</small>
    </>}
  </>;
}

function Commands({ mod, update }: Props) {
  const [index, select] = useState(0);
  const commands = mod.commands;
  const command = commands[index];
  function add() {
    const name = unique("action", commands.map(c => c.name));
    update({ ...mod, commands: [...commands, { name, title: "Open changes", pane: "changes" }] });
    select(commands.length);
  }
  function move(to: number) {
    const next = [...commands];
    [next[index], next[to]] = [next[to], next[index]];
    update({ ...mod, commands: next });
    select(to);
  }
  return <fieldset>
    <legend>Slash commands · {commands.length} of 16</legend>
    <div className="mod-command-bar">
      {commands.length > 0 && <select aria-label="Edit command" value={index} onChange={e => select(Number(e.target.value))}>
        {commands.map((cmd, i) => <option key={i} value={i}>/{mod.id}:{cmd.name}</option>)}
      </select>}
      <button type="button" disabled={commands.length >= 16} onClick={add}><Plus size={13}/>Add command</button>
    </div>
    {command && <>
      <CommandFields key={index} command={command} change={value => update({ ...mod, commands: commands.map((c, i) => i === index ? value : c) })}/>
      <div className="mod-command-bar">
        <button type="button" aria-label="Move command up" disabled={!index} onClick={() => move(index - 1)}><ChevronUp size={14}/></button>
        <button type="button" aria-label="Move command down" disabled={index + 1 >= commands.length} onClick={() => move(index + 1)}><ChevronDown size={14}/></button>
        <button type="button" onClick={() => {
          update({ ...mod, commands: commands.filter((_, i) => i !== index) }); select(Math.max(0, index - 1));
        }}><Trash2 size={13}/>Remove command</button>
      </div>
    </>}
  </fieldset>;
}

function PanelFields({ panel, change }: { panel: Panel; change: (value: Panel) => void }) {
  return <fieldset><legend>Panel</legend>
    <label>Panel title<input type="text" maxLength={48} value={panel.title} onChange={e => change({ ...panel, title: e.target.value })}/></label>
    <label>Panel description<textarea rows={2} maxLength={500} value={panel.description} onChange={e => change({ ...panel, description: e.target.value })}/></label>
    <label>Checklist<textarea rows={4} maxLength={2904} value={panel.checklist?.join("\n") ?? ""}
      onChange={e => change({ ...panel, checklist: e.target.value ? e.target.value.split("\n") : [] })}/></label>
    <small>One item per line. Up to 24 items, 120 characters each.</small>
  </fieldset>;
}

function defaultCanvas(): [string, string] {
  const style = getComputedStyle(document.documentElement);
  return [style.getPropertyValue("--workspace-mod-light").trim(), style.getPropertyValue("--workspace-mod-dark").trim()];
}

function ThemeFields({ theme, change }: { theme: Theme; change: (value: Theme) => void }) {
  return <fieldset><legend>Light and dark appearance</legend>
    <div className="mod-pair">
      <label>Light accent<input type="color" value={theme.light} onChange={e => change({ ...theme, light: e.target.value })}/></label>
      <label>Dark accent<input type="color" value={theme.dark} onChange={e => change({ ...theme, dark: e.target.value })}/></label>
    </div>
    <label><input type="checkbox" checked={!!theme.canvas} onChange={e => change({ ...theme, canvas: e.target.checked ? defaultCanvas() : undefined })}/>Custom background</label>
    {theme.canvas && <div className="mod-pair">
      <label>Light background<input type="color" value={theme.canvas[0]} onChange={e => change({ ...theme, canvas: [e.target.value, theme.canvas![1]] })}/></label>
      <label>Dark background<input type="color" value={theme.canvas[1]} onChange={e => change({ ...theme, canvas: [theme.canvas![0], e.target.value] })}/></label>
    </div>}
  </fieldset>;
}

export function ExtensionBuilder({ mod, update }: Props) {
  const patch = (part: Partial<Extension>) => update({ ...mod, ...part });
  return <div className="mod-builder">
    <div className="mod-pair">
      <label>Extension name<input type="text" maxLength={48} value={mod.title} onChange={e => patch({ title: e.target.value })}/></label>
      <label>Extension ID<input type="text" maxLength={31} value={mod.id} onChange={e => patch({ id: e.target.value })}/></label>
    </div>
    <small>IDs start with a lowercase letter and use lowercase letters, digits and hyphens.</small>
    <label>Description<textarea rows={2} maxLength={240} value={mod.description} onChange={e => patch({ description: e.target.value })}/></label>
    <Commands mod={mod} update={update}/>
    <div className="mod-command-bar">
      <label><input type="checkbox" checked={!!mod.panel} onChange={e => patch({ panel: e.target.checked
        ? { title: mod.title, description: mod.description } : undefined })}/>Add panel</label>
      <label><input type="checkbox" checked={!!mod.theme} onChange={e => patch({ theme: e.target.checked
        ? { light: reviewDesk.theme.light, dark: reviewDesk.theme.dark } : undefined })}/>Add theme</label>
    </div>
    {mod.panel && <PanelFields panel={mod.panel} change={panel => patch({ panel })}/>}
    {mod.theme && <ThemeFields theme={mod.theme} change={theme => patch({ theme })}/>}
  </div>;
}

function sample(command: Command, args: string) {
  try { return expandCommand(command, args); }
  catch (error) { return error instanceof Error ? error.message : "Cannot preview this command."; }
}

export function ExtensionPreview({ mod }: { mod: Extension }) {
  const [args, setArgs] = useState("");
  const commands = extensionCommands({ installed: [{ extension: mod, enabled: true }], theme: null });
  return <section aria-label="Local extension preview" className="mod-preview">
    <strong>Preview · {mod.title}</strong>
    {mod.theme && <div className="mod-pair">
      <span style={{ color: mod.theme.light, background: mod.theme.canvas?.[0] ?? "var(--workspace-preview-light)" }}>Light theme</span>
      <span style={{ color: mod.theme.dark, background: mod.theme.canvas?.[1] ?? "var(--workspace-preview-dark)" }}>Dark theme</span>
    </div>}
    {mod.panel && <div>
      <strong>{mod.panel.title}</strong>
      <p>{mod.panel.description}</p>
      {mod.panel.checklist?.map((line, i) => <div key={i}>□ {line}</div>)}
    </div>}
    {commands.some(command => command.prompt) && <label>Sample arguments<input type="text" maxLength={256}
      placeholder="src/example.ts" value={args} onChange={e => setArgs(e.target.value)}/></label>}
    {commands.map(command => <div key={command.name}>
      <code>{command.slash}</code> · {command.title} <kbd>{command.shortcut}</kbd>
      {command.prompt ? <pre>{sample(command, args)}</pre> : <p>Opens {command.pane}</p>}
    </div>)}
    <small>Preview only. Nothing is sent or opened.</small>
  </section>;
}
