import { invoke } from "@tauri-apps/api/core";
import { requirePageKey } from "./pageKey.js";

let dirty = 0;

function notifyNative(value: boolean) {
  if (!window.__CODY_WORKBENCH_PAGE__) return;
  void invoke("workspace_editor_dirty", { pageKey: requirePageKey(), dirty: value }).catch(() => {});
}

export function guardEditor(showDiscard: () => void) {
  if (++dirty === 1) notifyNative(true);
  const warn = (event: BeforeUnloadEvent) => {
    event.preventDefault();
    event.returnValue = true;
  };
  const interceptReload = (event: KeyboardEvent) => {
    if (event.ctrlKey && !event.metaKey && event.target instanceof Element && event.target.closest('.workbench-terminal[data-program="tui"]')) return;
    if (event.shiftKey && event.key.toLowerCase() === "r" && event.target instanceof Element && event.target.closest(".ide-source")) return;
    if (event.key === "F5" || (event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "r") {
      event.preventDefault();
      event.stopPropagation();
      canCloseWorkbench();
    }
  };
  window.addEventListener("cody-editor-blocked", showDiscard);
  window.addEventListener("beforeunload", warn);
  window.addEventListener("keydown", interceptReload, true);
  return () => {
    if (--dirty === 0) notifyNative(false);
    window.removeEventListener("cody-editor-blocked", showDiscard);
    window.removeEventListener("beforeunload", warn);
    window.removeEventListener("keydown", interceptReload, true);
  };
}

// Never rely on window.confirm in a Tauri view. The dialog plugin makes it async.
export function canCloseWorkbench(): boolean {
  if (dirty) window.dispatchEvent(new Event("cody-editor-blocked"));
  return !dirty;
}
