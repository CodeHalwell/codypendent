import { useLayoutEffect, useSyncExternalStore } from "react";
import { canBackUp } from "./useRecovery.js";

interface Buffer { path: string; text: string }
interface Source {
  paths: string[];
  read: () => readonly Buffer[];
}

// The search dialog lives outside the editor tree. Register the mounted editor
// for its own checkout only. Neither DOM events nor storage carry buffer text.
const sources = new Map<string, Source>();
const listeners = new Set<() => void>();
function notify() { for (const listener of listeners) listener(); }
function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

export function useDiscoveryBuffers(repository: string, drafts: readonly Buffer[]) {
  useLayoutEffect(() => {
    if (!drafts.length) return;
    const source = { paths: drafts.map(file => file.path), read: () => drafts };
    sources.set(repository, source);
    notify();
    return () => {
      if (source !== sources.get(repository)) return;
      sources.delete(repository);
      notify();
    };
  }, [drafts, repository]);
}

function eligible(path: string) {
  return path.length > 0 && !/[\\:\u0000-\u001f]/.test(path)
    && path.split("/").every(part => !!part) && canBackUp(path);
}

export function useSearchBuffers(root: string, within: string) {
  const source = useSyncExternalStore(subscribe, () => sources.get(root));
  const prefix = within.trim().replace(/^\.\//, "").replace(/\/+$/, "");
  const paths = source?.paths.filter(p => !prefix || p === prefix || p.startsWith(prefix + "/")) ?? [];
  const included = paths.filter(eligible);
  // Materialise exactly the fields the local indexer accepts, and only after
  // the user opts in and runs Search. Never send saved baselines or errors.
  function read(): Buffer[] {
    if (!source || source !== sources.get(root)) throw Error("Editor changed. Search again.");
    if (included.length > 32) throw Error("Limit the folder to 32 or fewer unsaved files.");
    const files = source.read().filter(f => included.includes(f.path));
    const encoder = new TextEncoder();
    let total = 0;
    for (const file of files) {
      const size = encoder.encode(file.text).length;
      if (size > 512 * 1024) throw Error("An unsaved file exceeds 512 KiB. Narrow the folder or search saved files.");
      if (file.text.includes("\0")) throw Error("Unsaved binary data cannot be searched.");
      total += size;
    }
    if (total > 2 * 1024 * 1024) throw Error("Unsaved edits exceed 2 MiB. Limit the folder or file and try again.");
    return files.map(({ path, text }) => ({ path, text }));
  }
  return { source, count: included.length, excluded: paths.length - included.length, read };
}
