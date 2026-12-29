import { invoke } from "@tauri-apps/api/core";
import { requirePageKey } from "./pageKey.js";

export async function project<T>(repository: string, command: string, args: Record<string, unknown>) {
  return invoke<T>(command, { pageKey: requirePageKey(), repository, ...args });
}

export function filesChanged(repository: string) {
  window.dispatchEvent(new CustomEvent("cody-files-changed", { detail: { repository } }));
}
