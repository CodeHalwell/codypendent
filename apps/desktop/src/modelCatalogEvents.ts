export async function subscribeModelCatalog(changed: () => void, current: () => boolean): Promise<() => void> {
  const { listen } = await import("@tauri-apps/api/event");
  if (!current()) return () => undefined;
  return listen("model-catalog-updated", changed);
}
