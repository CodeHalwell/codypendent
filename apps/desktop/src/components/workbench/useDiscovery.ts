import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { requirePageKey } from "./pageKey.js";
import { useSearchBuffers } from "./discoveryBuffers.js";

export interface Site { name: string; kind: string; path: string; line: number }
export interface Link { relation: string; evidence: string; site: Site; via?: string }
export interface Hit { site: Site; reasons: string[]; links: Link[]; more_links: boolean }
export interface Report {
  result: { entries: Hit[]; total: number; next_offset?: number; ranking: string; note?: string };
  scan: {
    snapshot: string; file_only: number; files: number; symbols: number; reused: number; skipped: number;
    syntax_errors: number; limited: boolean; buffers?: number; skipped_buffers?: number; buffer_paths?: string[];
    disk_reused?: number; index_note?: string; vectors?: number; vector_reused?: number;
  };
}
export const address = (site: Site) => site.path + ":" + site.line;
export const qualified = (site: Site) => site.path + "#" + site.name;
export const countLabel = (n: number, word: string, plural = word + "s") => n + " " + (n === 1 ? word : plural);

interface Progress { id: string; done: number; total: number; stage: string }
interface Task {
  error?: string;
  progress?: Progress;
  busy?: boolean;
  cancelled?: boolean;
}

function cancelRequest(requestId: string) {
  try {
    void invoke("workspace_cancel_index", { requestId, pageKey: requirePageKey() }).catch(() => {});
  } catch { /* The workbench may already be closing. */ }
}

function useTask() {
  const id = useRef("");
  const [state, set] = useState<Task>({});
  const stop = useCallback(() => {
    const current = id.current;
    id.current = "";
    if (current) cancelRequest(current);
  }, []);
  useEffect(() => {
    const registration = listen<Progress>("workspace-index-progress", ({ payload }) => {
      if (id.current && id.current === payload.id) set({ busy: true, progress: payload });
    }).catch(() => undefined);
    return () => {
      stop();
      void registration.then(release => release?.()).catch(() => {});
    };
  }, [stop]);

  function reset() { stop(); set({}); }
  function cancel() { stop(); set({ cancelled: true }); }
  async function run<T>(work: (requestId: string) => Promise<T>, commit: (response: T) => void) {
    if (id.current) return;
    const requestId = crypto.randomUUID();
    id.current = requestId;
    set({ busy: true });
    try {
      const response = await work(requestId);
      if (id.current !== requestId) return;
      commit(response);
      set({});
    } catch (error) {
      if (id.current === requestId) set({ error: String(error) });
    } finally {
      if (id.current === requestId) id.current = "";
    }
  }
  return { ...state, cancel, reset, run };
}

function useIndexPreference(root: string) {
  const key = "codypendent.code-index." + root;
  const [keep, set] = useState(() => {
    try { return localStorage.getItem(key) === "true"; } catch { return false; }
  });
  const [note, message] = useState("");
  const [busy, wait] = useState(false);
  const [error, fail] = useState("");
  useEffect(() => {
    function sync(event: StorageEvent) {
      if (event.key === key || event.key === null) {
        set(event.newValue === "true");
        message("");
      }
    }
    window.addEventListener("storage", sync);
    return () => window.removeEventListener("storage", sync);
  }, [key]);
  function change(next: boolean) {
    fail("");
    try {
      if (next) localStorage.setItem(key, "true");
      else localStorage.removeItem(key);
      message(next ? "" : "Existing index files stay on disk until cleared.");
      set(next);
    } catch {
      if (!next) set(false);
      fail("Unable to save local index preferences.");
    }
  }
  async function clear() {
    if (busy) return;
    wait(true);
    message("");
    fail("");
    try {
      await invoke("workspace_forget_index", { repository: root, pageKey: requirePageKey() });
      change(false);
      message("Local index cleared.");
    } catch (error) { fail(String(error)); }
    finally { wait(false); }
  }
  return { keep, change, note, clear, busy, error };
}

interface Page { data: Report; offset: number }
interface Exploration { history: Hit[]; active: number }
const empty: Exploration = { history: [], active: -1 };

function sameSnapshot(a: Report, b?: Report) {
  if (a.scan.snapshot !== b?.scan.snapshot) {
    throw Error("The index changed since the last page. Search again to use the refreshed results.");
  }
}

export function useDiscovery(root: string, query: string, submit: number) {
  const [within, restrict] = useState("");
  const [semantic, embed] = useState(false);
  const [include, overlay] = useState(false);
  const [page, setPage] = useState<Page>();
  const [row, select] = useState(0);
  const [map, display] = useState(false);
  const [trail, explore] = useState(empty);
  const index = useIndexPreference(root);
  const drafts = useSearchBuffers(root, within);
  const task = useTask();
  const live = include;
  const tracing = query.includes("->");
  const persistent = !live && index.keep;
  const selected = page?.data.result.entries[row];
  const active = trail.history[trail.active] ?? selected;
  const ready = (!live || !!drafts.count) && !!query.trim() && !query.trim().endsWith("->") && !task.busy && !index.busy;
  const revision = include ? drafts.source : undefined;

  async function load(requestId: string, text: string, offset: number, rerank: boolean) {
    const buffers = live ? drafts.read() : undefined;
    return invoke<Report>("workspace_discover", {
      requestId, pageKey: requirePageKey(), repository: root, query: text, offset, within: within.trim(),
      semantic: rerank && !live, persistent, ...(buffers && { buffers }),
    });
  }

  function reset() {
    task.reset();
    setPage(undefined);
    select(0);
    display(false);
    explore(empty);
  }
  function run(offset = 0, paging = false) {
    if (!ready) return;
    reset();
    void task.run(id => load(id, query, offset, semantic && !tracing), data => {
      if (paging) {
        sameSnapshot(data, page?.data);
        if (data.result.ranking !== page?.data.result.ranking) throw Error("Ranking changed. Search again to start at the first page.");
      }
      setPage({ data, offset });
    });
  }
  function follow(site: Site) {
    if (!selected) return;
    void task.run(id => load(id, qualified(site), 0, semantic && !tracing), data => {
      sameSnapshot(data, page?.data);
      const matches = data.result.entries.filter(hit => hit.site.path === site.path && hit.site.name === site.name);
      if (matches.length !== 1) throw Error("Cannot identify a unique definition in this scan.");
      const prior = trail.active < 0 ? [selected] : trail.history.slice(0, trail.active + 1);
      const history = [...prior, matches[0]].slice(-32);
      explore({ history, active: history.length - 1 });
    });
  }
  function showMap(next: boolean) {
    task.reset();
    display(next);
    explore(empty);
  }
  function choose(next: number) { select(next); showMap(false); }
  function step(delta: number) {
    task.reset();
    explore({ ...trail, active: trail.active + delta });
  }
  useEffect(reset, [query, root, within, semantic, revision, live, persistent]);
  const last = useRef(submit);
  useEffect(() => {
    if (last.current !== submit) run();
    last.current = submit;
  }, [submit]);

  return {
    root, within, restrict, semantic, embed, include, overlay, index, drafts, task, live, tracing, persistent,
    ...page, ready, active, row, choose, run, follow, step, trail, map, showMap, reset,
  };
}
export type DiscoveryState = ReturnType<typeof useDiscovery>;
