import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { FolderPlus, X } from "lucide-react";
import { requirePageKey } from "./pageKey.js";
import { canCloseWorkbench } from "./editorGuard.js";
import { pendingRoot } from "./openFile.js";
import { FolderGlyph } from "./FileIcon.js";
import "./folders.css";

type Action = "list" | "add" | "remove";
export async function workspaceFolders(repository: string, action: Action = "list", path?: string) {
  const roots = await invoke<string[]>("workspace_folders", { pageKey: requirePageKey(), repository, action, path });
  return [repository, ...(Array.isArray(roots) ? roots : [])];
}

export function useFolders(primary: string, active: boolean) {
  const [roots, set] = useState([primary]);
  const [selected, focus] = useState(primary);
  const [error, fail] = useState("");
  const [busy, wait] = useState(false);
  const request = useRef(0);
  const select = useCallback((path: string) => {
    if (path !== selected && canCloseWorkbench()) focus(path);
  }, [selected]);
  const change = useCallback(async (action: Action, path?: string) => {
    if (action === "remove" && !canCloseWorkbench()) return;
    const id = ++request.current;
    wait(true);
    fail("");
    try {
      const next = await workspaceFolders(primary, action, path);
      if (id !== request.current) return;
      set(next);
      focus(old => next.includes(old) ? old : primary);
    } catch (e) { if (id === request.current) fail(String(e)); }
    finally { if (id === request.current) wait(false); }
  }, [primary]);
  useEffect(() => {
    if (!active) return;
    const load = () => void change("list");
    if (window.__CODY_WORKBENCH_PAGE__) load();
    else window.addEventListener("cody-workbench-ready", load, { once: true });
    return () => window.removeEventListener("cody-workbench-ready", load);
  }, [active, change]);
  useLayoutEffect(() => {
    if (!active) return;
    const follow = () => {
      const path = pendingRoot();
      if (path && roots.includes(path)) select(path);
    };
    follow();
    window.addEventListener("cody-open-file", follow);
    return () => window.removeEventListener("cody-open-file", follow);
  }, [active, select, roots]);
  return { selected, roots, select, change, busy, error, primary };
}

type Folders = ReturnType<typeof useFolders>;

export function AddFolder({ folders }: { folders: Folders }) {
  return <button className="wb-icon" type="button" title="Add folder to workspace" aria-label="Add folder to workspace"
    disabled={folders.busy} onClick={() => void folders.change("add")}><FolderPlus size={15} /></button>;
}

export function FolderList({ folders }: { folders: Folders }) {
  const { roots, primary, selected, busy, error, change, select } = folders;
  if (roots.length === 1 && !error) return null;
  return <div className="folder-switch">
    {error && <p role="alert">{error}</p>}
    {roots.map(root => <div key={root}>
      <button type="button" className="wb-row" aria-pressed={selected === root} onClick={() => select(root)} title={root}>
        <FolderGlyph path={root} root expanded={selected === root} /><bdi>{root.split(/[/\\]/).at(-1)}</bdi>
        {root === primary && <small>Agent</small>}
      </button>
      {root !== primary && <button className="wb-icon" type="button" disabled={busy} title="Remove folder from workspace"
        aria-label={"Remove folder from workspace " + root} onClick={() => void change("remove", root)}><X size={13} /></button>}
    </div>)}
    {selected !== primary && <p>Editing linked files. Agent, project tools and language servers use the primary checkout.</p>}
  </div>;
}
