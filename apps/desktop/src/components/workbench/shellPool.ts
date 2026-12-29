import { createRoot, type Root } from "react-dom/client";
import { stopSharing } from "./sharedTerminal.js";

interface Shells {
  element: HTMLDivElement;
  root: Root;
}
const pool = new Map<string, Shells>();

export function attachShells(repository: string, host: HTMLElement) {
  let cached = pool.get(repository);
  if (!cached) {
    const element = document.createElement("div");
    element.className = "shell-surface";
    cached = { element, root: createRoot(element) };
    pool.set(repository, cached);
  }
  host.append(cached.element);
  return cached.root;
}

export function detachShells(repository: string, host: HTMLElement) {
  const cached = pool.get(repository);
  if (!cached || cached.element.parentNode !== host) return;
  stopSharing(repository);
  cached.element.remove();
}

export function closeShells(repository: string | null) {
  const cached = repository && pool.get(repository);
  if (!repository || !cached) return;
  pool.delete(repository);
  stopSharing(repository);
  cached.root.unmount();
  cached.element.remove();
}
