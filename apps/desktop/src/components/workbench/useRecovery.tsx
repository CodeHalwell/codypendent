import { Message } from "./workspace.js";
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState } from "react";
import type { Buffer, Snapshot } from "./useBuffers.js";
import { requirePageKey } from "./pageKey.js";

type Reply = { enabled: boolean; drafts: Snapshot[] };
type Operation = "load" | "enable" | "forget" | "write";

export function canBackUp(path: string) {
  return !path.toLowerCase().split("/").some(part =>
    /^\.|credentials|secret|^id_(rsa|ecdsa|ed25519)$|\.(pem|key|p12)$/.test(part));
}

const queues = new Map<string, Promise<unknown>>();
function run(repository: string, action: Operation, drafts?: Snapshot[]) {
  const pageKey = requirePageKey();
  const send = () => invoke<Reply>("workspace_recovery", { pageKey, repository, request: { action, drafts } });
  const pending = (queues.get(repository) ?? Promise.resolve()).then(send, send);
  queues.set(repository, pending);
  const finish = () => { if (queues.get(repository) === pending) queues.delete(repository); };
  pending.then(finish, finish);
  return pending;
}

export function useRecovery(repository: string, dirty: Buffer[], restore: (items: Snapshot[]) => void) {
  const [enabled, status] = useState(false);
  const [busy, loading] = useState(true);
  const [error, fail] = useState("");
  const [excluded, skip] = useState(0);
  const latest = useRef({ dirty, restore });
  latest.current = { dirty, restore };
  const stamp = useRef(0);

  async function change(action: Operation) {
    const attempt = ++stamp.current;
    loading(true);
    try {
      const result = await run(repository, action);
      if (attempt !== stamp.current) return;
      if (result?.drafts.length) latest.current.restore(result.drafts);
      status(!!result?.enabled);
      fail("");
      skip(0);
    } catch (reason) {
      if (attempt === stamp.current) fail(String(reason));
    } finally {
      if (attempt === stamp.current) loading(false);
    }
  }

  useEffect(() => {
    const load = () => void change("load");
    if (window.__CODY_WORKBENCH_PAGE__) load();
    else window.addEventListener("cody-workbench-ready", load, { once: true });
    return () => {
      stamp.current++;
      window.removeEventListener("cody-workbench-ready", load);
    };
  }, [repository]);

  useEffect(() => {
    if (!enabled || busy) return;
    const attempt = ++stamp.current;
    const timer = window.setTimeout(async () => {
      const files = dirty.filter(file => canBackUp(file.path));
      skip(dirty.length - files.length);
      try {
        await run(repository, "write", files.map(({ path, expected, text }) => ({ path, expected, text })));
        if (attempt === stamp.current) fail("");
      } catch (reason) {
        if (attempt === stamp.current) fail(String(reason));
      }
    }, dirty.length ? 300 : 0);
    return () => window.clearTimeout(timer);
  }, [dirty, repository, enabled, busy]);

  return { enabled, busy, error, excluded, toggle: () => void change(enabled ? "forget" : "enable"), forget: () => void change("forget") };
}

export type Recovery = ReturnType<typeof useRecovery>;

export function RecoveryNotice({ recovery }: { recovery: Recovery }) {
  if (recovery.error) return <Message error>Local recovery unavailable · {recovery.error}</Message>;
  if (recovery.excluded > 0) return <Message>{recovery.excluded} hidden or sensitive drafts excluded from recovery.</Message>;
  return null;
}
