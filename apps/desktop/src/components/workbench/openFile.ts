import { useLayoutEffect } from "react";
import type { Target } from "./language/client.js";

let pending: { repository: string; path: string; line: number; character: number } | undefined;

export const pendingRoot = () => pending?.repository;

export function openFile(repository: string, path: string, line = 1, character = 1) {
  pending = { repository, path, line, character };
  window.dispatchEvent(new CustomEvent("cody-open-file", { detail: pending }));
}

export function useOpenFile(repository: string, active: boolean, jump: (target: Target) => void) {
  useLayoutEffect(() => {
    const open = (event?: Event) => {
      const target = event ? (event as CustomEvent).detail : pending;
      if (!target?.path || (target.repository && target.repository !== repository)) return;
      if (!active) { pending = target; return; }
      pending = undefined;
      jump({ path: target.path, line: Math.max(0, (target.line || 1) - 1), character: Math.max(0, (target.character || 1) - 1) });
    };
    open();
    window.addEventListener("cody-open-file", open);
    return () => window.removeEventListener("cody-open-file", open);
  }, [active, repository, jump]);
}
