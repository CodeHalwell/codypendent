import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { requirePageKey } from "./pageKey.js";
import { useDiscoveryBuffers } from "./discoveryBuffers.js";
import { guardEditor } from "./editorGuard.js";

export interface Snapshot { path: string; expected: string; text: string }
export interface Buffer extends Snapshot {
  saving?: boolean;
  error?: string;
  manual?: boolean;
  recovered?: boolean;
  saved?: boolean;
  automatic?: boolean;
}

export function lineEndings(original: string, value: string) {
  return original.includes("\r\n") && !original.replaceAll("\r\n", "").includes("\n")
    ? value.replace(/\r?\n/g, "\r\n") : value;
}

const isDirty = (draft: Buffer) => !!draft.saving || draft.text !== draft.expected;

function useGuard(dirty: Buffer[], path: string | null, reveal: (file: string) => void) {
  const [discard, ask] = useState("");
  const pending = useRef<() => void>(() => {});
  pending.current = () => {
    const current = dirty.find(item => item.path === path) ?? dirty[0];
    if (!current) return;
    reveal(current.path);
    ask(current.path);
  };
  const active = dirty.length > 0;
  useLayoutEffect(() => {
    if (active) return guardEditor(() => pending.current());
  }, [active]);
  return { discard, ask };
}

function useAutoSave(enabled: boolean, dirty: Buffer[], save: (file: string, auto: boolean) => Promise<void>) {
  useEffect(() => {
    if (!enabled) return;
    const timer = window.setTimeout(() => {
      for (const file of dirty) {
        if (!file.saving && !file.manual && !file.error) void save(file.path, true);
      }
    }, 1250);
    return () => window.clearTimeout(timer);
  }, [enabled, dirty]);
}

export function useBuffers(repository: string, path: string | null, reveal: (file: string) => void, autoSave: boolean) {
  const [buffers, set] = useState(() => new Map<string, Buffer>());
  const live = useRef(buffers);
  const [dirty, update] = useState<Buffer[]>([]);
  useDiscoveryBuffers(repository, dirty);
  const { discard, ask } = useGuard(dirty, path, reveal);

  function replace(next: Map<string, Buffer>) {
    live.current = next;
    set(next);
    update([...next.values()].filter(isDirty));
  }

  function restore(files: Snapshot[]) {
    const next = new Map(live.current);
    for (const file of files) {
      if (!next.has(file.path)) next.set(file.path, { ...file, manual: true, recovered: true });
    }
    replace(next);
  }

  function put(draft: Buffer) {
    replace(new Map(live.current).set(draft.path, draft));
  }

  function remove(file: string) {
    if (live.current.get(file)?.saving) return;
    const next = new Map(live.current);
    next.delete(file);
    replace(next);
    ask("");
  }

  function edit(file: string, expected: string, text = expected, manual = false) {
    const previous = live.current.get(file);
    if (previous?.saving && !previous.automatic) return;
    ask("");
    put({ path: file, expected, text: lineEndings(expected, text), manual: manual || previous?.manual,
      recovered: previous?.recovered, saving: previous?.saving, automatic: previous?.automatic });
  }

  async function save(file: string, automatic = false) {
    const snapshot = live.current.get(file);
    if (!snapshot || snapshot.saving || !isDirty(snapshot)) return;
    const { text, expected } = snapshot;
    put({ ...snapshot, saving: true, automatic, error: "" });
    try {
      await invoke("workspace_save_file", { pageKey: requirePageKey(), repository, path: file, expected, text });
      // A background write may finish after more typing. Advance only the
      // disk baseline and keep those edits for the next guarded save.
      const latest = live.current.get(file);
      if (latest && latest.text !== text) put({ ...latest, expected: text, saving: false });
      else put({ path: file, text, expected: text, saved: true, automatic });
      if (!automatic) ask("");
      window.dispatchEvent(new CustomEvent("cody-files-changed", { detail: { repository } }));
    } catch (error) {
      put({ ...(live.current.get(file) ?? snapshot), saving: false, error: String(error) });
    }
  }

  useAutoSave(autoSave && !discard, dirty, save);
  const saveAll = async () => {
    for (const draft of dirty) {
      if (live.current.get(draft.path) === draft) await save(draft.path);
    }
  };
  const beforeClose = (file: string) => {
    const current = live.current.get(file);
    if (current && isDirty(current)) {
      reveal(file);
      ask(file);
      return false;
    }
    remove(file);
    return true;
  };
  return { buffers, dirty, discard, ask, edit, save, saveAll, remove, beforeClose, restore };
}
export type Buffers = ReturnType<typeof useBuffers>;
