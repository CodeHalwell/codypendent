import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { App } from "../src/App.js";
import * as config from "../src/components/localConfig.js";
import type { DesktopTransport } from "../src/transport.js";
import { ContinuityTransport } from "./fixtures/ContinuityTransport.js";

vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => undefined) }));

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: Error) => void;
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
}

async function openApp() {
  const initial = deferred<config.RunDefaults>();
  const nextB = deferred<config.RunDefaults>();
  const nextC = deferred<config.RunDefaults>();
  let pinned: string | null = null;
  vi.spyOn(config, "shellAvailable").mockReturnValue(true);
  vi.spyOn(config.localConfigClient, "runDefaults").mockImplementation(() => {
    if (pinned === "fixture-B") return nextB.promise;
    if (pinned === "fixture-C") return nextC.promise;
    return initial.promise;
  });
  vi.spyOn(config.localConfigClient, "setRunModel").mockImplementation(async model => { pinned = model; });
  vi.spyOn(config.localConfigClient, "listModels").mockResolvedValue({
    configured: true, models_path: "/fixture/models.toml", warnings: [], pinned: "fixture-A",
    models: ["A", "B", "C"].map(name => ({ id: `fixture-${name}`, provider: "openai", model: name,
      provider_id: null, base_url: "", context_tokens: 8192, key: { state: "missing" } })),
  });
  vi.spyOn(config.localConfigClient, "discoverModels").mockResolvedValue({
    added: [], default_model: "fixture-A", detected: [], warnings: [], available_default_profiles: ["fixture-A"],
  });
  const transport = new ContinuityTransport();
  render(<App initialView="sessions" makeTransport={() => transport as unknown as DesktopTransport} />);
  await screen.findByRole("textbox", { name: "Objective" });
  await waitFor(() => expect(config.localConfigClient.runDefaults).toHaveBeenCalled());
  return { initial, nextB, nextC, transport };
}

async function choose(model: "B" | "C") {
  fireEvent.click(screen.getByTitle("Choose the model for your next run"));
  const option = await screen.findByRole("button", { name: `Use Fixture ${model}` });
  await act(async () => fireEvent.click(option));
  expect(screen.getByTitle("Choose the model for your next run").textContent).toContain(`Fixture ${model}`);
}

afterEach(() => vi.restoreAllMocks());

it("refreshes the actual Ask mode after an early pin and ignores the delayed initial defaults", async () => {
  const fixture = await openApp();
  await choose("B");
  expect(screen.getByTitle("Choose the mode for your next run").textContent).toContain("Choose mode");
  await act(async () => fixture.nextB.resolve({ mode: { type: "Ask" }, model: "fixture-B" }));
  expect(screen.getByTitle("Choose the mode for your next run").textContent).toContain("Ask mode");
  await act(async () => fixture.initial.resolve({ mode: { type: "Ask" }, model: "fixture-A" }));
  expect(screen.getByTitle("Choose the mode for your next run").textContent).toContain("Ask mode");
  expect(screen.getByTitle("Choose the model for your next run").textContent).toContain("Fixture B");
  expect(fixture.transport.starts).toEqual([]);
});

it("keeps the accepted model and an unknown mode when refreshing settings fails", async () => {
  const fixture = await openApp();
  await choose("B");
  await act(async () => fixture.nextB.reject(new Error("Settings unavailable")));
  await act(async () => fixture.initial.resolve({ mode: { type: "Ask" }, model: "fixture-A" }));
  expect(screen.getByTitle("Choose the mode for your next run").textContent).toContain("Choose mode");
  expect(screen.getByTitle("Choose the model for your next run").textContent).toContain("Fixture B");
  expect(screen.getByLabelText("Run configuration").textContent).not.toContain("Build");
  expect(fixture.transport.starts).toEqual([]);
});

it("keeps the latest pin when an earlier model's defaults finish later", async () => {
  const fixture = await openApp();
  await act(async () => fixture.initial.resolve({ mode: { type: "Review" }, model: "fixture-A" }));
  fireEvent.change(screen.getByRole("textbox", { name: "Objective" }), { target: { value: "Keep this draft" } });
  await choose("B");
  expect(screen.getByTitle("Choose the mode for your next run").textContent).toContain("Review mode");
  await choose("C");
  await act(async () => fixture.nextC.resolve({ mode: { type: "Review" }, model: "fixture-C" }));
  await act(async () => fixture.nextB.resolve({ mode: { type: "Ask" }, model: "fixture-B" }));
  expect(screen.getByTitle("Choose the mode for your next run").textContent).toContain("Review mode");
  expect(screen.getByTitle("Choose the model for your next run").textContent).toContain("Fixture C");
  expect(screen.getByRole("textbox", { name: "Objective" })).toHaveProperty("value", "Keep this draft");
  expect(config.localConfigClient.setRunModel).toHaveBeenNthCalledWith(1, "fixture-B");
  expect(config.localConfigClient.setRunModel).toHaveBeenNthCalledWith(2, "fixture-C");
  expect(fixture.transport.starts).toEqual([]);
});
