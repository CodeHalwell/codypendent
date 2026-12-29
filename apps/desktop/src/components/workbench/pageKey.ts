declare global {
  interface Window {
    __CODY_WORKBENCH_PAGE__?: string;
  }
}

/** The native page-load hook gives only the main document this capability. */
export function requirePageKey(): string {
  const key = window.__CODY_WORKBENCH_PAGE__;
  if (!key || window.top !== window) {
    throw new Error("Open the workbench in the Codypendent desktop app.");
  }
  return key;
}
