import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../src/App.js";
import { sendObjective } from "./fixtures/sendObjective.js";
import { ModelDiscoveryPanel } from "../src/components/ModelDiscoveryPanel.js";
import { ModelPicker } from "../src/components/ModelPicker.js";
import * as config from "../src/components/localConfig.js";
import type { DesktopTransport } from "../src/transport.js";
import { ContinuityTransport } from "./fixtures/ContinuityTransport.js";

vi.mock("@tauri-apps/api/core", async original => ({
  ...await original<typeof import("@tauri-apps/api/core")>(),
  invoke: async (command: string) => {
    if (command === "scratch_checkout") return "/tmp/scratch";
    throw Error("Unexpected command " + command);
  },
}));
const { listeners } = vi.hoisted(() => ({ listeners: new Map<string, Set<() => void>>() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async (event: string, callback: () => void) => {
  const callbacks = listeners.get(event) ?? new Set<() => void>();
  callbacks.add(callback); listeners.set(event, callbacks);
  return () => { callbacks.delete(callback); };
}) }));
function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: Error) => void;
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
}
const report: config.ModelDiscovery = { added: ["fixture-fast"], default_model: "fixture-fast", detected: [], warnings: [] };
const modelView = (ids: string[], pinned: string | null = null): config.ModelsView => ({ models_path: "/fixture/models.toml", configured: true, warnings: [], pinned,
  models: ids.map(id => ({ id, model: id, provider: "openai", provider_id: null, base_url: "", context_tokens: 8192, key: { state: "missing" } })),
});
const catalogChanged = () => { for (const callback of listeners.get("model-catalog-updated") ?? []) callback(); };
beforeEach(() => { listeners.clear(); localStorage.clear(); });
afterEach(() => { vi.restoreAllMocks(); });
async function startup(configured: string[] = [], sessions: string[] = [], transport = new ContinuityTransport()) {
  const scan = deferred<config.ModelDiscovery>();
  let models = modelView(configured);
  let defaults: config.RunDefaults = { mode: { type: "Ask" }, model: null };
  vi.spyOn(config, "shellAvailable").mockReturnValue(true);
  vi.spyOn(config.localConfigClient, "discoverModels").mockImplementation(() => scan.promise);
  vi.spyOn(config.localConfigClient, "runDefaults").mockImplementation(async () => defaults);
  vi.spyOn(config.localConfigClient, "listModels").mockImplementation(async () => models);
  vi.spyOn(config.localConfigClient, "setRunModel").mockImplementation(async model => { defaults = { ...defaults, model }; });
  for (const id of sessions) transport.sessions.push({ session_id: id, title: id, state: "open",
    created_at: "2026-12-10T00:00:00Z", updated_at: "2026-12-10T00:00:00Z" });
  render(<App initialView="sessions" makeTransport={() => transport as unknown as DesktopTransport} />);
  await screen.findByLabelText("codypendentd connected");
  await waitFor(() => expect(config.localConfigClient.discoverModels).toHaveBeenCalledOnce());
  return { scan, transport, publish: (ids = ["fixture-fast"], model: string | null = "fixture-fast") => {
    models = modelView(ids, model); defaults = { ...defaults, model }; catalogChanged();
  } };
}
describe("startup model discovery", () => {
  it("keeps the welcome screen on picker cancellation and opens the selected project", async () => {
    const pickRepository = vi.fn()
      .mockResolvedValueOnce(null)
      .mockResolvedValueOnce({ name: "Lab", path: "/tmp/lab" });
    const transport = Object.assign(new ContinuityTransport(), { currentRepository: async () => null, pickRepository });
    const f = await startup(["fixture-fast"], [], transport);
    await act(async () => f.scan.resolve(report));
    const add = await screen.findByRole("button", { name: "Add project" });
    await act(async () => { fireEvent.click(add); });
    expect(add.isConnected).toBe(true);
    expect(add).toHaveProperty("disabled", false);
    await act(async () => { fireEvent.click(add); });
    await screen.findByLabelText("Repository: /tmp/lab");
    expect(screen.queryByRole("button", { name: "Add project" })).toBeNull();
    expect(pickRepository).toHaveBeenCalledTimes(2);
  });

  it("starts a scratch checkout from the welcome screen without opening the picker", async () => {
    window.__CODY_WORKBENCH_PAGE__ = "test";
    try {
      const transport = Object.assign(new ContinuityTransport(), {
        currentRepository: async () => null, pickRepository: vi.fn(),
        setRepository: async (path: string) => ({ name: "scratch", path }),
      });
      const f = await startup(["fixture-fast"], [], transport);
      await act(async () => f.scan.resolve(report));
      fireEvent.click(await screen.findByRole("button", { name: "Start without a project" }));
      await screen.findByLabelText("Repository: /tmp/scratch");
      expect(transport.pickRepository).not.toHaveBeenCalled();
    } finally {
      delete window.__CODY_WORKBENCH_PAGE__;
    }
  });

  it("starts scratch chat with a fresh session after automatic reconnect", async () => {
    window.__CODY_WORKBENCH_PAGE__ = "test";
    try {
      let selection = { name: "initial", path: "/tmp/initial" };
      const transport = Object.assign(new ContinuityTransport(), {
        currentRepository: async () => selection,
        setRepository: async (path: string) => (selection = { name: "scratch", path }),
      });
      const f = await startup(["fixture-fast"], ["old"], transport);
      await act(async () => f.scan.resolve(report));
      await act(async () => { fireEvent.click(await screen.findByLabelText("Session old")); });
      const send = async (value: string) => {
        fireEvent.change(screen.getByLabelText("Objective"), { target: { value } });
        await sendObjective();
      };
      await send("first chat");
      await screen.findByText("Reply to: first chat");
      fireEvent.click(screen.getByLabelText(/^Repository:/));
      fireEvent.click(await screen.findByText(/Scratch chat · new empty project/));
      await screen.findByLabelText("Repository: /tmp/scratch");
      await screen.findByLabelText("Objective");
      expect(screen.queryByText("Reply to: first chat")).toBeNull();
      await send("fresh question");
      await waitFor(() => expect(f.transport.starts.at(-1)).toEqual({ objective: "fresh question", sessionId: null }));
    } finally {
      delete window.__CODY_WORKBENCH_PAGE__;
    }
  });

  it("retires a send waiting for discovery even when the same chat is reopened", async () => {
    const f = await startup([], ["A", "B"]);
    const choose = async (id: string) => act(async () => { fireEvent.click(await screen.findByLabelText(`Session ${id}`)); });
    const send = async (value: string) => {
      fireEvent.change(screen.getByLabelText("Objective"), { target: { value } });
      await sendObjective();
    };
    await choose("A");
    await send("Old draft");
    await choose("B");
    expect(screen.getByRole("button", { name: "New chat" })).toHaveProperty("disabled", false);
    await choose("A");
    await send("Corrected draft");
    expect(f.transport.starts).toEqual([]);
    await act(async () => f.publish());
    await act(async () => f.scan.resolve(report));
    expect(f.transport.starts).toEqual([{ objective: "Corrected draft", sessionId: "A" }]);
  });

  it.each([true, false])("accepts Automatic after adding the first model (catalog event received: %s)", async (received) => {
    const f = await startup();
    const api = config.localConfigClient;
    vi.spyOn(api, "listProviders").mockResolvedValue({ providers: [{ id: "ollama", name: "Ollama", local: true,
      available: true, requires_key: false, community_consent_required: false }] } as config.ProvidersView);
    vi.spyOn(api, "listCatalogModels").mockResolvedValue({ models: [], warnings: [], live_listing_unavailable: "" });
    vi.spyOn(api, "listModelReadiness").mockResolvedValue([]);
    vi.spyOn(api, "addModel").mockImplementation(async ({ displayId }) => {
      vi.mocked(api.listModels).mockResolvedValue(modelView([displayId]));
      if (received) catalogChanged();
    });
    await act(async () => f.scan.resolve({ ...report, added: [], default_model: null }));
    fireEvent.click(await screen.findByRole("button", { name: "Open model settings" }));
    fireEvent.click(await screen.findByRole("button", { name: "Add model" }));
    const form = within(await screen.findByTestId("add-model-flow"));
    fireEvent.change(await form.findByLabelText("Provider"), { target: { value: "ollama" } });
    fireEvent.change(await form.findByPlaceholderText("provider-side model name"), { target: { value: "qwen" } });
    fireEvent.click(form.getByRole("button", { name: "Add model" }));
    await screen.findByRole("button", { name: "Use" });
    if (received) expect(screen.queryByText(/No models are configured yet/)).toBeNull();
    fireEvent.click(screen.getByLabelText("Sessions View"));
    fireEvent.change(await screen.findByLabelText("Objective"), { target: { value: "Review changes" } });
    await sendObjective();
    expect(f.transport.starts).toEqual([{ objective: "Review changes", sessionId: null }]);
    expect(screen.queryByText(/No models are configured yet/)).toBeNull();
  });

  it("runs Automatic selection with configured models while discovery is still pending", async () => {
    const fixture = await startup(["fixture-fast"]);
    fireEvent.click(screen.getByTitle("Choose the model for your next run"));
    const automatic = await screen.findByRole("button", { name: /Automatic selection/ });
    await act(async () => fireEvent.click(automatic));
    fireEvent.change(screen.getByRole("textbox", { name: "Objective" }), { target: { value: "Use automatic selection" } });
    await sendObjective();
    await waitFor(() => expect(fixture.transport.starts).toEqual([{ objective: "Use automatic selection", sessionId: null }]));
    await act(async () => fixture.scan.resolve(report));
    expect(fixture.transport.starts).toHaveLength(1);
  });
  it("keeps an empty catalog from releasing a waiting objective and says why", async () => {
    const fixture = await startup();
    fireEvent.change(screen.getByRole("textbox", { name: "Objective" }), { target: { value: "Keep this draft" } });
    await sendObjective();
    await act(async () => fixture.publish([], null));
    expect(fixture.transport.starts).toEqual([]);
    await act(async () => fixture.scan.resolve({ ...report, added: [], default_model: null }));
    expect(fixture.transport.starts).toEqual([]);
    expect(screen.getByRole("textbox", { name: "Objective" })).toHaveProperty("value", "Keep this draft");
    // A settled scan with no configured models must be VISIBLE: the composer
    // keeps the draft, and the reason (plus the way out) is on screen.
    const notice = await screen.findByText(/No models are configured yet/);
    fireEvent.click(within(notice).getByRole("button", { name: "Open model settings" }));
  });
  it("keeps visible feedback after a failed models read on an empty catalog", async () => {
    const fixture = await startup();
    await act(async () => fixture.scan.resolve({ ...report, added: [], default_model: null }));
    vi.mocked(config.localConfigClient.listModels).mockRejectedValue(new Error("Models file unreadable"));
    await act(async () => catalogChanged());
    // The replacing read failed: the screen says so (rather than silently
    // dropping into the empty-catalog state or closing the submit gate).
    expect((await screen.findByText(/Could not read configured models: Models file unreadable/))).toBeTruthy();
    fireEvent.change(screen.getByRole("textbox", { name: "Objective" }), { target: { value: "draft" } });
    await sendObjective();
    expect(fixture.transport.starts).toEqual([]);
  });
  it("keeps a failed model-list read from releasing a waiting Automatic objective", async () => {
    const fixture = await startup();
    vi.mocked(config.localConfigClient.listModels).mockRejectedValue(new Error("Models file unreadable"));
    fireEvent.change(screen.getByRole("textbox", { name: "Objective" }), { target: { value: "Keep this failed-read draft" } });
    await sendObjective();
    await act(async () => fixture.publish(["fixture-fast"], null));
    expect(fixture.transport.starts).toEqual([]);
    expect((await screen.findByText(/Could not read configured models: Models file unreadable/)).getAttribute("role")).toBe("alert");
    await act(async () => fixture.scan.resolve(report));
    expect(fixture.transport.starts).toEqual([]);
    expect(screen.getByRole("textbox", { name: "Objective" })).toHaveProperty("value", "Keep this failed-read draft");
  });
  it("refreshes an open picker from a persisted partial catalog before the scan finishes", async () => {
    const fixture = await startup();
    fireEvent.click(screen.getByTitle("Choose the model for your next run"));
    const dialog = await screen.findByRole("dialog", { name: "Choose run model" });
    const search = within(dialog).getByRole("searchbox");
    fireEvent.change(search, { target: { value: "fast" } });
    await act(async () => fixture.publish());
    expect(await within(dialog).findByRole("button", { name: "Use Fixture Fast" })).toBeTruthy();
    expect(search).toHaveProperty("value", "fast");
    expect(fixture.transport.starts).toEqual([]);
    await act(async () => fixture.scan.resolve(report));
  });
  it("releases an already submitted objective as soon as its first default is persisted", async () => {
    const fixture = await startup();
    fireEvent.change(screen.getByRole("textbox", { name: "Objective" }), { target: { value: "Use the first available model" } });
    await sendObjective();
    expect(fixture.transport.starts).toEqual([]);
    expect(screen.getByRole("button", { name: "New chat" })).toHaveProperty("disabled", true);
    await act(async () => fixture.publish());
    await waitFor(() => expect(fixture.transport.starts).toEqual([{ objective: "Use the first available model", sessionId: null }]));
    await act(async () => fixture.scan.resolve(report));
    expect(fixture.transport.starts).toHaveLength(1);
  });
  it("reports a failed startup scan while keeping an existing selected model usable", async () => {
    const fixture = await startup();
    await act(async () => fixture.publish());
    await act(async () => fixture.scan.reject(new Error("Agent discovery stopped unexpectedly")));
    expect((await screen.findByText(/Could not finish finding models: Agent discovery stopped unexpectedly/)).getAttribute("role")).toBe("alert");
    expect(screen.getByTitle("Choose the model for your next run").textContent).toContain("Fixture Fast");
  });
  it("uses an explicitly selected partial result for a waiting objective without waiting for slow providers", async () => {
    const fixture = await startup();
    fireEvent.change(screen.getByRole("textbox", { name: "Objective" }), { target: { value: "Use my selected model" } });
    await sendObjective();
    await act(async () => fixture.publish(["fixture-fast"], null));
    fireEvent.click(screen.getByTitle("Choose the model for your next run"));
    const option = await screen.findByRole("button", { name: "Use Fixture Fast" });
    await act(async () => fireEvent.click(option));
    await waitFor(() => expect(fixture.transport.starts).toEqual([{ objective: "Use my selected model", sessionId: null }]));
    await act(async () => fixture.scan.resolve(report));
    expect(fixture.transport.starts).toHaveLength(1);
    expect(screen.getByTitle("Choose the model for your next run").textContent).toContain("Fixture Fast");
  });
  it("does not invoke a discovery completion callback after its panel unmounts", async () => {
    const scan = deferred<config.ModelDiscovery>();
    const onDiscovered = vi.fn();
    const client = { discoverModels: () => scan.promise } as unknown as config.LocalConfigClient;
    const view = render(<ModelDiscoveryPanel client={client} onDiscovered={onDiscovered} />);
    fireEvent.click(screen.getByRole("button", { name: "Scan again" }));
    view.unmount();
    await act(async () => scan.resolve(report));
    expect(onDiscovered).not.toHaveBeenCalled();
  });
  it("keeps the newer catalog when an initial models read finishes after a rescan", async () => {
    const initial = deferred<config.ModelsView>();
    const listModels = vi.fn().mockReturnValueOnce(initial.promise).mockResolvedValue(modelView(["fixture-fast"]));
    const client = { listModels, discoverModels: vi.fn().mockResolvedValue(report) } as unknown as config.LocalConfigClient;
    render(<ModelPicker client={client} />);
    fireEvent.click(screen.getByRole("button", { name: "Scan again" }));
    await screen.findByText("Fixture Fast");
    await act(async () => initial.resolve(modelView([])));
    expect(screen.queryByText("Fixture Fast")).toBeTruthy();
  });
});
