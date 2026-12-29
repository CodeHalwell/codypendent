import { ExternalLink } from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import type { Pane } from "./preferences.js";
import { requirePageKey } from "./pageKey.js";
import { openFile } from "./openFile.js";

export const panels = ["browser", "search", "changes"];
export const channel = "codypendent:studio-windows";

export function PopOut({ panel, address }: { panel: Pane | null; address?: string }) {
  const [error, fail] = useState("");
  if (!panel || !panels.includes(panel) || location.hash.startsWith("#studio-")) return null;
  async function detach() {
    fail("");
    try { await invoke("detach_panel", { pageKey: requirePageKey(), panel, address: address ?? null }); }
    catch (reason) { fail(String(reason)); }
  }
  return <>
    <button className="workspace-icon-button" title="Open separate window" type="button"
      aria-label={"Detach " + panel} onClick={detach}><ExternalLink size={14}/></button>
    {error && <span role="alert">{error}</span>}
  </>;
}

export function usePanelActions(repository: string | null, ask: (text: string) => void, change: (next: Pane) => void,
  running: boolean, runId?: string | null) {
  useEffect(() => {
    if (!("BroadcastChannel" in window)) return;
    const connection = new BroadcastChannel(channel);
    const send = () => connection.postMessage({ type: "workspace", repository, running, runId });
    connection.onmessage = ({ data }) => {
      if (data?.type === "ready") send();
      if (!repository || data?.repository !== repository) return;
      if (data.type === "draft" && typeof data.text === "string" && data.text.length <= 12000) ask(data.text);
      if (data.type === "open" && typeof data.path === "string" && Number.isInteger(data.line)) {
        change("files");
        openFile(repository, data.path, data.line);
      }
    };
    send();
    return () => connection.close();
  }, [repository, ask, change, running, runId]);
}
