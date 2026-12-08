import { act, renderHook, waitFor } from "@testing-library/react";
import { StrictMode } from "react";
import { beforeEach, expect, it, vi } from "vitest";
import { useStartupModelDiscovery } from "../src/useStartupModelDiscovery.js";
import type { ModelDiscovery, ModelsView } from "../src/components/localConfig.js";
const { subscribe } = vi.hoisted(() => ({ subscribe: vi.fn() }));
vi.mock("../src/modelCatalogEvents.js", () => ({ subscribeModelCatalog: subscribe }));
function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: Error) => void;
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
}
const emptyCatalog = async (): Promise<ModelsView> => ({ models: [], configured: false, models_path: "", warnings: [], pinned: null });
const report: ModelDiscovery = { added: [], default_model: null, detected: [], warnings: [] };
beforeEach(() => { subscribe.mockReset().mockResolvedValue(() => undefined); });

it("retires a StrictMode subscription before discovery starts and removes its late listener", async () => {
  const first = deferred<() => void>();
  const remove = vi.fn();
  subscribe.mockReturnValueOnce(first.promise);
  const scan = deferred<ModelDiscovery>();
  const client = { listModels: emptyCatalog, discoverModels: vi.fn(() => scan.promise) };
  const hook = renderHook(({ epoch }) => useStartupModelDiscovery(true, client, epoch),
    { wrapper: StrictMode, initialProps: { epoch: 1 } });
  await act(async () => undefined);
  expect(hook.result.current.error).toBeNull();
  expect(subscribe).toHaveBeenCalledTimes(2);
  expect(client.discoverModels).toHaveBeenCalledOnce();
  await act(async () => first.resolve(remove));
  expect(remove).toHaveBeenCalledOnce();
  expect(client.discoverModels).toHaveBeenCalledOnce();
  hook.unmount();
  await act(async () => scan.resolve(report));
});

it("wakes a waiting submit when a selected model becomes available while the scan remains pending", async () => {
  const scan = deferred<ModelDiscovery>();
  const client = { listModels: emptyCatalog, discoverModels: vi.fn(() => scan.promise) };
  const hook = renderHook(() => useStartupModelDiscovery(true, client));
  await act(async () => undefined);
  let available = false;
  let accepted: boolean | undefined;
  void hook.result.current.waitForModel(() => available).then(value => { accepted = value; });
  await act(async () => undefined);
  expect(accepted).toBeUndefined();
  await act(async () => { available = true; hook.result.current.notifySelection(); });
  expect(accepted).toBe(true);
  expect(hook.result.current.pending).toBe(true);
  await act(async () => scan.resolve(report));
});

it("cancels waiting submissions and ignores old completion/events after a connection epoch changes", async () => {
  const old = deferred<ModelDiscovery>();
  const next = deferred<ModelDiscovery>();
  const client = { listModels: emptyCatalog, discoverModels: vi.fn().mockReturnValueOnce(old.promise).mockReturnValueOnce(next.promise) };
  const hook = renderHook(({ epoch }) => useStartupModelDiscovery(true, client, epoch), { initialProps: { epoch: 1 } });
  await act(async () => undefined);
  const oldEvent = subscribe.mock.calls[0][0] as () => void;
  let accepted: boolean | undefined;
  void hook.result.current.waitForModel(() => false).then(value => { accepted = value; });
  await act(async () => hook.rerender({ epoch: 2 }));
  expect(accepted).toBe(false);
  const revision = hook.result.current.catalogRevision;
  await act(async () => { oldEvent(); old.resolve(report); });
  expect(hook.result.current.catalogRevision).toBe(revision);
  expect(hook.result.current.pending).toBe(true);
  expect(hook.result.current.settled).toBe(false);
  await act(async () => next.resolve(report));
  expect(hook.result.current.settled).toBe(true);
});

it("shows scan failures, retries explicitly and settles a proven empty catalog", async () => {
  const retry = deferred<ModelDiscovery>();
  const client = { listModels: emptyCatalog, discoverModels: vi.fn().mockRejectedValueOnce(new Error("Agent process exited")).mockReturnValueOnce(retry.promise) };
  const hook = renderHook(() => useStartupModelDiscovery(true, client));
  await act(async () => undefined);
  expect(hook.result.current.error).toContain("Agent process exited");
  expect(hook.result.current.settled).toBe(true);
  await act(async () => hook.result.current.retry());
  expect(hook.result.current.error).toBeNull();
  expect(hook.result.current.pending).toBe(true);
  await act(async () => retry.resolve(report));
  expect(hook.result.current.pending).toBe(false);
  expect(hook.result.current.error).toBeNull();
  expect(await hook.result.current.waitForModel(() => false)).toBe(false);
});

it("retains subscription errors while still completing an authoritative discovery read", async () => {
  subscribe.mockRejectedValue(new Error("Native event channel unavailable"));
  const client = { listModels: emptyCatalog, discoverModels: vi.fn().mockResolvedValue(report) };
  const hook = renderHook(() => useStartupModelDiscovery(true, client));
  await act(async () => undefined);
  expect(client.discoverModels).toHaveBeenCalledOnce();
  expect(hook.result.current.error).toContain("Native event channel unavailable");
  expect(hook.result.current.settled).toBe(true);
  expect(hook.result.current.catalogRevision).toBe(1);
});

it("ignores an older positive catalog read after a newer empty catalog response", async () => {
  const old = deferred<ModelsView>();
  const scan = deferred<ModelDiscovery>();
  const client = { listModels: vi.fn().mockReturnValueOnce(old.promise).mockImplementation(emptyCatalog),
    discoverModels: vi.fn(() => scan.promise) };
  const hook = renderHook(() => useStartupModelDiscovery(true, client));
  await act(async () => undefined);
  const changed = subscribe.mock.calls[0][0] as () => Promise<void>;
  await act(async () => changed());
  let accepted: boolean | undefined;
  void hook.result.current.waitForModel(() => false).then(value => { accepted = value; });
  const configured = await emptyCatalog();
  configured.configured = true;
  configured.models.push({ id: "known-model", provider: "acp", model: "known-model", provider_id: null,
    base_url: "", context_tokens: 8192, key: { state: "missing" } });
  await act(async () => old.resolve(configured));
  expect(accepted).toBeUndefined();
  expect(hook.result.current.pending).toBe(true);
  hook.unmount();
  await act(async () => scan.resolve(report));
  expect(accepted).toBe(false);
});

it("waits for the latest catalog read when an advisory supersedes the scan's final read", async () => {
  const final = deferred<ModelsView>();
  const latest = deferred<ModelsView>();
  const scan = deferred<ModelDiscovery>();
  const client = { listModels: vi.fn().mockImplementationOnce(emptyCatalog).mockReturnValueOnce(final.promise).mockReturnValueOnce(latest.promise),
    discoverModels: vi.fn(() => scan.promise) };
  const hook = renderHook(() => useStartupModelDiscovery(true, client));
  await waitFor(() => expect(client.listModels).toHaveBeenCalledOnce());
  let accepted: boolean | undefined;
  void hook.result.current.waitForModel(() => false).then(value => { accepted = value; });
  await act(async () => scan.resolve(report));
  expect(client.listModels).toHaveBeenCalledTimes(2);
  const changed = subscribe.mock.calls[0][0] as () => Promise<void>;
  act(() => { void changed(); });
  expect(client.listModels).toHaveBeenCalledTimes(3);
  const empty = await emptyCatalog();
  await act(async () => final.resolve(empty));
  expect(accepted).toBeUndefined();
  expect(hook.result.current.pending).toBe(true);
  const configured = { ...empty, configured: true, models: [{ id: "known-model", provider: "acp", model: "known-model", provider_id: null,
    base_url: "", context_tokens: 8192, key: { state: "missing" as const } }] };
  await act(async () => latest.resolve(configured));
  expect(accepted).toBe(true);
  expect(hook.result.current.settled).toBe(true);
});
