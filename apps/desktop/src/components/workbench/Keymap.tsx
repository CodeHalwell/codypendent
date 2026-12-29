import { useEffect, useState } from "react";
import { Keyboard, RotateCcw } from "lucide-react";
import type { ToolProps } from "./developerTools.js";
import { paneCommands } from "./Workbench.js";
import { bindShortcut, keyChord, useBindings } from "./keyBindings.js";
import { extensionCommands, useExtensions } from "./extensionLibrary.js";
import "./keymap.css";

const commands = [
  { id: "editor:everywhere", title: "Search Everywhere", key: "Double Shift" },
  { id: "editor:open", title: "Quick Open", key: "⌘P / Ctrl-P" },
  { id: "editor:symbols", title: "Go to symbol", key: "⇧⌘O / Ctrl-Shift-O" },
  { id: "action:new-session", title: "New chat", key: "⌘N / Ctrl-N" },
  { id: "action:sidebar", title: "Toggle sidebar", key: "⌘B / Ctrl-B" },
  { id: "layout:workbench", title: "Layout • Workbench", key: "—" },
  { id: "layout:classic", title: "Layout • Chat", key: "—" },
  ...paneCommands,
];

function modifier(event: KeyboardEvent) {
  return event.repeat || ["Shift", "Control", "Meta", "Alt"].includes(event.key);
}

export function Keymap({ active }: ToolProps) {
  const [query, filter] = useState("");
  const [target, record] = useState("");
  const [error, report] = useState("");
  const library = useExtensions();
  const bindings = useBindings();
  useEffect(() => {
    if (!active) { record(""); return; }
    if (!target) return;
    const capture = (e: KeyboardEvent) => {
      if (e.key === "Tab") { record(""); return; }
      e.preventDefault();
      e.stopImmediatePropagation();
      if (e.key === "Escape") { record(""); return; }
      if (modifier(e)) return;
      const key = keyChord(e);
      if (!key) { report("Use Cmd or Ctrl with Alt or Shift and a letter or number."); return; }
      try {
        bindShortcut(target, key, extensionCommands(library).map(c => c.shortcut));
        report("");
        record("");
      } catch (e) { report(String(e)); }
    };
    window.addEventListener("keydown", capture, true);
    return () => window.removeEventListener("keydown", capture, true);
  }, [active, target, library]);
  const reset = (id: string) => {
    record("");
    try { bindShortcut(id, "", []); report(""); }
    catch (e) { report(String(e)); }
  };
  return <section className="wb-keymap" data-recording-key={target || undefined} aria-label="Customise shortcuts">
    <header><Keyboard size={18} />Keyboard shortcuts</header>
    <input type="search" aria-label="Find command or shortcut" placeholder="Find command or shortcut" value={query} onChange={e => filter(e.target.value)} />
    <p>Record an extra shortcut with Ctrl or Cmd, Alt or Shift and a letter or number. Defaults stay available. Esc cancels recording.</p>
    {error && <p role="alert">{error}</p>}
    <div className="wb-scroll">{commands.filter(c => [c.title, c.key, bindings[c.id]].join(" ").toLowerCase().includes(query.trim().toLowerCase()))
      .map(c => <div className="binding-row" key={c.id}>
        <div>{c.title}{c.key !== "—" && <small>{c.key}</small>}</div>
        <button type="button" aria-label={"Record shortcut for " + c.title} aria-pressed={target === c.id}
          onClick={() => { report(""); record(target === c.id ? "" : c.id); }}>{target === c.id ? "Press keys…" : bindings[c.id] || "Record"}</button>
        <button type="button" disabled={!bindings[c.id]} title="Reset shortcut" aria-label={"Reset " + c.title}
          onClick={() => reset(c.id)}><RotateCcw size={13} /></button>
      </div>)}
    </div>
  </section>;
}
