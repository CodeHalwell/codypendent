import { createContext, useContext, useLayoutEffect, useState, type ReactNode } from "react";
import { canBackUp } from "./useRecovery.js";

export type Direction = "rows" | "columns" | "auto";
export interface Geometry { direction: Direction; ratio: number }
export const defaults: Geometry = { direction: "auto", ratio: 50 };

interface Editor {
  tabs: string[];
  path: string | null;
  recent: string[];
  split: boolean;
  pinned: string;
  geometry: Geometry;
}
interface Preview { path: string; line?: number }

const createSessions = () => ({ editors: new Map<string, Editor>(), previews: new Map<string, Preview>() });
const Sessions = createContext<ReturnType<typeof createSessions> | null>(null);

export function FileSessions({ children }: { children: ReactNode }) {
  const [sessions] = useState(createSessions);
  return <Sessions value={sessions}>{children}</Sessions>;
}

export function useFileSessions() {
  return useContext(Sessions);
}

function valid(file: unknown): file is string {
  return typeof file === "string" && file.length < 4096 && !/[\\:\0]/.test(file)
    && file.split("/").every(name => name.length > 0) && canBackUp(file);
}

// Keep only relative paths, never source text, model choices or auto-save state.
function layout(value: Editor): Editor {
  const tabs = Array.from(new Set(value.tabs.filter(valid))).slice(0, 64);
  const path = value.path && tabs.includes(value.path) ? value.path : tabs[0] ?? null;
  const pinned = value.split === true && value.pinned !== path && tabs.includes(value.pinned) ? value.pinned : "";
  const { direction, ratio } = value.geometry ?? defaults;
  return {
    tabs, path, recent: tabs.slice(-12).reverse(), pinned, split: !!path && value.split === true,
    geometry: {
      direction: direction === "rows" || direction === "columns" ? direction : "auto",
      ratio: Number.isFinite(ratio) ? Math.min(80, Math.max(20, ratio)) : 50,
    },
  };
}

function restore(key: string) {
  try {
    const data = localStorage.getItem(key);
    if (data) return layout(JSON.parse(data));
  } catch { /* ignore invalid, missing and unavailable storage */ }
}

export function useTabsSession(repository: string) {
  const key = "codypendent.tabs." + repository;
  const editors = useFileSessions()?.editors;
  const [previous] = useState(() => restore(key));
  const [saved] = useState(() => editors?.get(repository) ?? previous);
  const [remember, persist] = useState(!!previous);
  const [error, fail] = useState("");
  const [geometry, resize] = useState(saved?.geometry ?? defaults);

  function toggle() {
    try {
      if (remember) localStorage.removeItem(key);
      persist(!remember);
      fail("");
    } catch { fail("Cannot clear this checkout’s saved tabs."); }
  }

  function save(editor: Editor) {
    editors?.set(repository, editor);
    if (!remember) return;
    try {
      localStorage.setItem(key, JSON.stringify(layout(editor)));
      fail("");
    } catch { fail("Cannot save this checkout’s open tabs."); }
  }
  return { saved, save, geometry, resize, remember, toggle, error };
}

export function useStoreTabs(session: ReturnType<typeof useTabsSession>, files: Omit<Editor, "geometry">) {
  const { tabs, path, recent, split, pinned } = files;
  useLayoutEffect(() => {
    session.save({ tabs, path, recent, split, pinned, geometry: session.geometry });
  }, [tabs, path, recent, split, pinned, session.geometry, session.remember]);
}
