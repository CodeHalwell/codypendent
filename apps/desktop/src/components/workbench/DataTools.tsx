import { useRef, useState, type KeyboardEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Check, Copy } from "lucide-react";
import { requirePageKey } from "./pageKey.js";
import "./dataTools.css";

export function useDataCommand<T>(command: "database_query" | "rest_send") {
  const [state, set] = useState<{ data?: T; error?: string; pending?: boolean }>({});
  const busy = useRef(false);
  async function run(args: Record<string, unknown>) {
    if (busy.current) return;
    busy.current = true;
    set({ pending: true });
    try {
      const data = await invoke<T>(command, { ...args, pageKey: requirePageKey() });
      set({ data });
    } catch (error) {
      set({ error: error instanceof Error ? error.message : String(error) });
    } finally {
      busy.current = false;
    }
  }
  return { ...state, run };
}

export function runShortcut(event: KeyboardEvent, run: () => void) {
  if (event.key !== "Enter" || !(event.metaKey || event.ctrlKey) || event.nativeEvent.isComposing) return;
  event.preventDefault();
  event.stopPropagation();
  if (!event.repeat) run();
}

export function CopyText({ text }: { text: string }) {
  const [copied, set] = useState<string>();
  const [failed, fail] = useState(false);
  async function copy() {
    try {
      await navigator.clipboard.writeText(text);
      set(text);
      fail(false);
    } catch {
      fail(true);
    }
  }
  return <button type="button" disabled={!text} onClick={copy} title="Copy the displayed text">
    {copied === text ? <Check size={13} /> : <Copy size={13} />}
    {failed ? "Copy failed" : copied === text ? "Copied" : "Copy"}
  </button>;
}
