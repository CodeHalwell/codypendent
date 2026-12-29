import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { requirePageKey } from "./pageKey.js";

type Action = "open" | "back" | "forward" | "reload" | "sync" | "close";
interface Status { url: string; loading: boolean; error: string; back: boolean; forward: boolean }
const initial: Status = { url: "", loading: false, error: "", back: false, forward: false };

function measure(element: HTMLElement | null) {
  if (!element || document.hidden || element.closest("[hidden], [inert]")) return null;
  if (document.querySelector('[aria-modal="true"]:not([hidden]), dialog[open]')) return null;
  const { x, y, width, height } = element.getBoundingClientRect();
  if (!width || !height) return null;
  const hit = document.elementFromPoint(x + width / 2, y + height / 2);
  if (hit && !element.contains(hit)) return null;
  return { x, y, width, height, viewport: innerWidth };
}

function overlayChanged(change: MutationRecord) {
  if (change.type === "attributes") return true;
  const nodes = [...change.addedNodes, ...change.removedNodes];
  return nodes.some(node => node instanceof Element && (node.matches("[aria-modal], dialog") || node.querySelector("[aria-modal], dialog")));
}

export function usePagePreview(url: string | undefined, revision: number) {
  const native = "__TAURI_INTERNALS__" in window && navigator.platform.startsWith("Mac");
  const element = useRef<HTMLDivElement>(null);
  const [status, set] = useState(initial);
  const send = useRef<(action: Action, url?: string) => void>(() => {});
  const queue = useRef(Promise.resolve());
  const enabled = native && Boolean(url);

  useLayoutEffect(() => {
    if (!enabled) return;
    const owner = crypto.randomUUID();
    let disposed = false;
    let refreshing = false;
    let previous = "";
    const command = async (action: Action, address?: string) => {
      if (disposed && action !== "close") return;
      try {
        const request = { owner, action, url: address, bounds: measure(element.current) };
        const reply = await invoke<Status | null>("browser_preview", { pageKey: requirePageKey(), request });
        const current = JSON.stringify(reply);
        if (disposed || !reply || (action === "sync" && previous === current)) return;
        previous = current;
        set(reply);
      } catch (reason) {
        previous = "";
        if (!disposed) set(old => ({ ...old, loading: false, error: String(reason) }));
      }
    };
    const dispatch = (action: Action, address?: string) => {
      if (action === "sync" && refreshing) return;
      if (action === "sync") refreshing = true;
      queue.current = queue.current.then(() => command(action, address)).finally(() => {
        if (action === "sync") refreshing = false;
      });
    };
    send.current = dispatch;
    const refresh = () => dispatch("sync");
    const observer = new ResizeObserver(refresh);
    if (element.current) observer.observe(element.current);
    const overlays = new MutationObserver(records => {
      if (records.some(overlayChanged)) refresh();
    });
    overlays.observe(document.body, { subtree: true, childList: true, attributes: true, attributeFilter: ["hidden", "inert", "open", "aria-modal"] });
    const timer = window.setInterval(refresh, 320);
    window.addEventListener("resize", refresh);
    document.addEventListener("visibilitychange", refresh);
    return () => {
      disposed = true;
      window.clearInterval(timer);
      observer.disconnect();
      overlays.disconnect();
      window.removeEventListener("resize", refresh);
      document.removeEventListener("visibilitychange", refresh);
      dispatch("close");
    };
  }, [enabled]);

  useEffect(() => {
    if (!native || !url) return;
    set({ ...initial, url, loading: true });
    send.current("open", url);
  }, [native, revision, url]);

  return { native, status, element, act: (action: Action) => send.current(action) };
}
