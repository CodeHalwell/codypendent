import { useEffect, useLayoutEffect, useState } from "react";

const standard = ["files", "changes", "terminal", "tui", "browser", "agents"] as const;
export const extra = { search: "Project search", tests: "Test explorer", debug: "Debugger", pins: "Pinned context", updates: "Updates",
  tasks: "Run and build", environments: "Docker and SSH", dependencies: "Dependencies", database: "Database explorer", rest: "REST client", market: "Extension marketplace", keymap: "Customise shortcuts"
};
export const tools = [...standard, ...Object.keys(extra) as (keyof typeof extra)[]] as const;
export type Tool = typeof tools[number];
export type Builtin = Tool | "mods";
export type Pane = Builtin | `mod:${string}`;
export const accents = ["amber", "ocean", "fern", "iris"] as const;
export const cats = ["midnight", "ember", "petrol", "cobalt", "lilac", "mint", "rose", "graphite"] as const;
const allAccents = [...accents, ...cats];
export interface Mod {
  version: 1;
  accent: typeof allAccents[number];
  dock: "right" | "bottom";
  compact: boolean;
  mono: boolean;
  pinned: Tool[];
  width: number;
  height: number;
}

export const defaults: Mod = {
  version: 1, accent: "ocean", dock: "right", compact: false, mono: false,
  pinned: [...standard], width: 43, height: 42,
};
const key = "codypendent.workbench.v1";

function validSize(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value) && value >= 25 && value <= 75;
}

export function parseMod(json: string): Mod {
  if (json.length > 4096) throw Error("Mod is too large.");
  const mod = JSON.parse(json);
  if (!mod || mod.version !== 1 || !allAccents.includes(mod.accent)
    || !["right", "bottom"].includes(mod.dock) || typeof mod.compact !== "boolean"
    || typeof mod.mono !== "boolean" || !validSize(mod.width) || !validSize(mod.height)
    || !Array.isArray(mod.pinned) || mod.pinned.some((t: Tool) => !tools.includes(t))
    || new Set(mod.pinned).size !== mod.pinned.length
    || Object.keys(mod).some(k => !Object.hasOwn(defaults, k))) throw Error("Invalid mod.");
  return mod;
}

const toolbarKey = "codypendent.workbench.toolbar.v2";
export function readMod(): Mod {
  try {
    const stored = parseMod(localStorage.getItem(key) ?? "");
    const oldDefault = standard.filter(tool => tool !== "tui");
    if (!localStorage.getItem(toolbarKey) && stored.pinned.join() === oldDefault.join()) {
      return { ...stored, pinned: [...standard] };
    }
    return stored;
  } catch { return defaults; }
}

function useWindowStyle(mod: Mod) {
  useLayoutEffect(() => {
    const { dataset } = document.body;
    dataset.accent = mod.accent;
    dataset.cat = String(cats.some(name => name === mod.accent));
    dataset.mono = String(mod.mono);
    return () => {
      delete dataset.accent;
      delete dataset.cat;
      delete dataset.mono;
    };
  }, [mod.accent, mod.mono]);
}

export function useMod() {
  const [mod, setMod] = useState(readMod);
  useWindowStyle(mod);
  useEffect(() => {
    const sync = (event: StorageEvent) => {
      if (!event.key || event.key === key) setMod(readMod());
    };
    window.addEventListener("storage", sync);
    return () => window.removeEventListener("storage", sync);
  }, []);
  useEffect(() => {
    if (location.hash.startsWith("#studio-")) return;
    try {
      localStorage.setItem(key, JSON.stringify(mod));
      localStorage.setItem(toolbarKey, "1");
    } catch { /* Session only. */ }
  }, [mod]);
  return { mod, update: (patch: Partial<Mod>) => setMod(current => ({ ...current, ...patch })) };
}
