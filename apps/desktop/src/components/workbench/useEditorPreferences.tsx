import { useEffect, useState } from "react";

export interface Options { direct?: boolean; autosave?: boolean; predict?: string; advanced: boolean; map: boolean; sticky?: boolean; mapText?: boolean; vim: boolean; split: boolean }

export function readEditorSettings(): Options {
  try {
    const prefs = JSON.parse(localStorage.getItem("codypendent.editor") ?? "{}");
    return { direct: prefs.direct === true, advanced: prefs.advanced === true, split: false, map: prefs.map !== false, sticky: prefs.sticky !== false, mapText: prefs.mapText === true, vim: prefs.vim === true };
  } catch { return { advanced: false, split: false, map: true, sticky: true, mapText: false, vim: false }; }
}

export function useEditorPreferences(tabs: string[], path: string | null, saved?: { split: boolean; pinned: string }) {
  const [options, set] = useState(() => ({ ...readEditorSettings(), split: saved?.split ?? false }));
  const [pinned, pin] = useState(saved?.pinned ?? "");
  useEffect(() => {
    const refresh = (event: StorageEvent) => {
      if (event.key === "codypendent.editor") set(old => ({ ...old, ...readEditorSettings(), split: old.split }));
    };
    window.addEventListener("storage", refresh);
    return () => window.removeEventListener("storage", refresh);
  }, []);
  const update = (patch: Partial<Options>) => {
    const next = { ...options, ...patch };
    if (!next.split) pin("");
    set(next);
    try { localStorage.setItem("codypendent.editor", JSON.stringify({ ...next, autosave: undefined, predict: undefined })); } catch { /* session only */ }
  };
  const select = options.split && path && tabs.length > 1 && <select className="ide-pinned" aria-label="Split file"
    title="Choose another open file for the second editor" value={pinned} onChange={event => {
      pin(event.target.value);
    }}>
    <option value="">Linked view</option>
    {tabs.filter(tab => tab !== path).map(tab => <option key={tab} value={tab}>{tab}</option>)}
  </select>;
  return { options, update, pinned, pin, select };
}
