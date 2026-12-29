import reviewDesk from "./review-desk.json";
import { useSyncExternalStore } from "react";
import { tools, type Pane } from "./preferences.js";

// Local UI extensions are data only. A mod can draft a prompt or show a panel,
// never submit chat, evaluate code or invoke a native command.
export type Shortcut = string;
export type ModAction = { name: string; title: string; shortcut?: Shortcut; prompt?: string; pane?: Pane };
export type Extension = {
  id: string; version: 1; title: string; description: string;
  theme?: { light: string; dark: string; canvas?: [string, string] };
  panel?: { title: string; description: string; checklist?: string[] };
  commands: ModAction[];
};
export type Installed = { extension: Extension; enabled: boolean };
export type Library = { installed: Installed[]; theme: string | null };
export type Command = ModAction & { slash: string; owner: string };

const slug = /^[a-z][a-z0-9-]{0,30}$/;
const colour = /^#[a-f0-9]{6}$/i;
const shortcut = /^Ctrl\+Shift\+[A-Z0-9]$/;
const str = (s: unknown, max: number) => typeof s === "string" && s.trim() && s.length <= max && !/[\x00-\x08\x0b-\x1f\x7f]/.test(s);
const keys = (v: object, allowed: string[]) => !!v && typeof v === "object" && !Array.isArray(v)
  && Object.keys(v).every(key => allowed.includes(key));

export function parseExtension(text: string): Extension {
  if (text.length > 32768) throw Error("A mod can be up to 32 KB.");
  let mod: Extension;
  try { mod = JSON.parse(text); } catch { throw Error("Check the JSON syntax."); }
  if (!keys(mod, ["version", "id", "title", "description", "theme", "panel", "commands"]) || mod.version !== 1
      || typeof mod.id !== "string" || !slug.test(mod.id) || !str(mod.title, 48) || !str(mod.description, 240)
      || !Array.isArray(mod.commands) || mod.commands.length > 16 || !(mod.panel || mod.theme || mod.commands.length))
    throw Error("Expected a v1 mod with an id, title, description and commands array.");
  validateAppearance(mod);
  validateCommands(mod.commands);
  return mod;
}

function validateAppearance({ theme, panel }: Extension) {
  if (theme !== undefined && (!keys(theme, ["light", "dark", "canvas"])
    || ![theme.light, theme.dark].every(c => typeof c === "string" && colour.test(c))
    || theme.canvas !== undefined && (!Array.isArray(theme.canvas) || theme.canvas.length !== 2
      || !theme.canvas.every(c => typeof c === "string" && colour.test(c))))) throw Error("Use six-digit hex colours for each theme.");
  if (panel !== undefined && (!keys(panel, ["title", "description", "checklist"]) || !str(panel.title, 48)
    || !str(panel.description, 500) || panel.checklist !== undefined && (!Array.isArray(panel.checklist)
      || panel.checklist.length > 24 || !panel.checklist.every(t => str(t, 120))))) throw Error("Invalid mod panel.");
}

function validateCommands(commands: ModAction[]) {
  const names = new Set<string>();
  for (const cmd of commands) {
    if (!keys(cmd, ["name", "title", "shortcut", "prompt", "pane"]) || typeof cmd.name !== "string" || !slug.test(cmd.name)
      || names.has(cmd.name) || !str(cmd.title, 72) || (cmd.shortcut !== undefined && (typeof cmd.shortcut !== "string" || !shortcut.test(cmd.shortcut)))
      || (cmd.prompt !== undefined) === (cmd.pane !== undefined)
      || (cmd.prompt !== undefined ? !str(cmd.prompt, 4096) : ![...tools, "mods"].some(p => p === cmd.pane)))
      throw Error("Give each command a unique name, a title, and either a prompt or a built-in pane. Shortcuts use Ctrl+Shift+letter or digit.");
    names.add(cmd.name);
  }
}

export const example = parseExtension(JSON.stringify(reviewDesk));

const storage = "codypendent.mods.v1";
const empty: Library = { installed: [], theme: null };
function checkShortcuts(mod: Extension, used: Set<string>) {
  for (const { shortcut: key } of mod.commands) {
    if (!key) continue;
    if (used.has(key)) throw Error(key + " is already in use.");
    used.add(key);
  }
}

function validate(next: Library): Library {
  if (!Array.isArray(next.installed) || next.installed.length > 24) throw Error("Up to 24 mods can be installed.");
  const ids = new Set(), shortcuts = new Set(["Ctrl+Shift+B", "Ctrl+Shift+K"]);
  const installed = next.installed.map(({ extension, enabled }) => {
    const mod = parseExtension(JSON.stringify(extension));
    if (ids.has(mod.id) || typeof enabled !== "boolean") throw Error("That mod is already installed.");
    ids.add(mod.id);
    if (enabled) checkShortcuts(mod, shortcuts);
    return { extension: mod, enabled };
  });
  const theme = installed.some(x => x.enabled && x.extension.id === next.theme && x.extension.theme) ? next.theme : null;
  return { installed, theme };
}
function load(requireValid = false): Library {
  try {
    const raw = localStorage.getItem(storage);
    return raw === null ? empty : validate(JSON.parse(raw));
  } catch {
    if (requireValid) throw Error("Could not read the existing extensions. Nothing was overwritten.");
    return empty;
  }
}

let snapshot: Library | undefined;
const listeners = new Set<() => void>();
function storageChanged(event: StorageEvent) {
  if (event.key !== storage && event.key !== null) return;
  snapshot = load();
  for (const listener of listeners) listener();
}
function subscribe(fn: () => void) {
  if (!listeners.size) window.addEventListener("storage", storageChanged);
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
    if (!listeners.size) {
      snapshot = undefined;
      window.removeEventListener("storage", storageChanged);
    }
  };
}
export const useExtensions = () => useSyncExternalStore(subscribe, () => snapshot ??= load());
export function saveExtensions(next: Library, previous?: Library, bindings: string[] = []) {
  const result = validate(next);
  const used = new Set(previous ? extensionCommands(previous).map(command => command.shortcut) : []);
  const conflict = extensionCommands(result).find(({ shortcut: key }) => key && !used.has(key) && bindings.includes(key));
  if (conflict) throw Error(conflict.shortcut + " is already assigned in Customise shortcuts.");
  if (previous && JSON.stringify(previous) !== JSON.stringify(load(true))) {
    snapshot = load();
    for (const listener of listeners) listener();
    throw Error("Extensions changed in another window. Review the current copies before saving.");
  }
  localStorage.setItem(storage, JSON.stringify(result));
  snapshot = listeners.size ? result : undefined;
  for (const listener of listeners) listener();
}
export function extensionCommands(library: Library): Command[] {
  return library.installed.filter(x => x.enabled).flatMap(({ extension }) =>
    extension.commands.map(cmd => ({ ...cmd, slash: "/" + extension.id + ":" + cmd.name, owner: extension.title })));
}
export function expandCommand(command: Command, args: string) {
  const template = command.prompt ?? "";
  const copies = template.split("$ARGUMENTS").length - 1;
  if (template.length + Math.max(1, copies) * args.length > 65536)
    throw Error("This extension would create a draft over 64K characters.");
  return (template.includes("$ARGUMENTS") ? template.replaceAll("$ARGUMENTS", () => args) : template + " " + args).trim();
}
