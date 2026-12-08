import { StrictMode } from "react";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { ModelContextDialog } from "../src/components/ModelContextDialog.js";
import { ModelPicker } from "../src/components/ModelPicker.js";
import type { LocalConfigClient, ModelRow, ModelsView } from "../src/components/localConfig.js";

const model: ModelRow = { id: "local-qwen", provider: "openai-compatible", provider_id: "ollama", model: "qwen3.5:2b",
  base_url: "http://127.0.0.1:11434/v1", context_tokens: 32768, context_editable: true, key: { state: "missing" } };
function props() {
  return { model, client: { setModelContext: vi.fn().mockResolvedValue(65536) },
    onSaved: vi.fn().mockResolvedValue(undefined), onClose: vi.fn() };
}

it("saves the model-specific context under StrictMode and waits for its refresh", async () => {
  const p = props(); let refreshed!: () => void;
  p.onSaved.mockReturnValue(new Promise<void>(done => { refreshed = done; }));
  render(<StrictMode><ModelContextDialog {...p} /></StrictMode>);
  const input = screen.getByRole("spinbutton", { name: "Context length (tokens)" });
  expect(document.activeElement).toBe(input);
  expect(input).toHaveProperty("value", "32768");
  fireEvent.change(input, { target: { value: "65536" } });
  fireEvent.click(screen.getByRole("button", { name: "Save context" }));
  await screen.findByRole("button", { name: "Saving…" });
  expect(input).toHaveProperty("disabled", true);
  expect(p.client.setModelContext).toHaveBeenCalledWith("local-qwen", 65536);
  expect(p.onClose).not.toHaveBeenCalled();
  await act(async () => refreshed());
  expect(p.onClose).toHaveBeenCalledOnce();
});

it.each(["", "0", "-1", "12.5", "2000001"])("refuses invalid context %s without saving", async value => {
  const p = props(); render(<ModelContextDialog {...p} />);
  fireEvent.change(screen.getByRole("spinbutton"), { target: { value } });
  fireEvent.click(screen.getByRole("button", { name: "Save context" }));
  expect((await screen.findByRole("alert")).textContent).toContain("whole number");
  expect(p.client.setModelContext).not.toHaveBeenCalled();
  expect(p.onClose).not.toHaveBeenCalled();
});

it("keeps the requested value visible when persistence fails", async () => {
  const p = props(); p.client.setModelContext.mockRejectedValue(new Error("Policy file is unreadable"));
  render(<ModelContextDialog {...p} />);
  fireEvent.change(screen.getByRole("spinbutton"), { target: { value: "65536" } });
  fireEvent.click(screen.getByRole("button", { name: "Save context" }));
  expect((await screen.findByRole("alert")).textContent).toContain("unreadable");
  expect(screen.getByRole("spinbutton")).toHaveProperty("value", "65536");
  expect(p.onSaved).not.toHaveBeenCalled(); expect(p.onClose).not.toHaveBeenCalled();
});

it("does not report success if the backend returns a different value", async () => {
  const p = props(); p.client.setModelContext.mockResolvedValue(8192);
  render(<ModelContextDialog {...p} />);
  fireEvent.click(screen.getByRole("button", { name: "Save context" }));
  expect((await screen.findByRole("alert")).textContent).toContain("differs from the requested value");
  expect(p.onClose).not.toHaveBeenCalled();
});

it("ignores a retired dialog's pending save result", async () => {
  const p = props(); let saved!: (value: number) => void;
  p.client.setModelContext.mockReturnValue(new Promise<number>(done => { saved = done; }));
  const view = render(<ModelContextDialog {...p} />);
  fireEvent.click(screen.getByRole("button", { name: "Save context" }));
  view.unmount(); await act(async () => saved(32768));
  expect(p.onSaved).not.toHaveBeenCalled(); expect(p.onClose).not.toHaveBeenCalled();
});

it("can cancel with Escape without changing configuration", () => {
  const p = props(); render(<ModelContextDialog {...p} />);
  fireEvent.keyDown(screen.getByRole("spinbutton"), { key: "Escape" });
  expect(p.onClose).toHaveBeenCalledOnce(); expect(p.client.setModelContext).not.toHaveBeenCalled();
});

it("offers local context editing and refreshes the row without changing the chosen model", async () => {
  let view: ModelsView = { models: [model, { ...model, id: "hosted", context_editable: false, model: "coder:cloud" }],
    models_path: "/fixture/models.toml", configured: true, warnings: [], pinned: model.id };
  const api: LocalConfigClient = {
    listModels: vi.fn(async () => view), setRunModel: vi.fn(), addModel: vi.fn(), removeModel: vi.fn(),
    listProviders: vi.fn(), listCatalogModels: vi.fn(), listApiKeys: vi.fn(), setApiKey: vi.fn(), removeApiKey: vi.fn(),
    listModes: vi.fn(), runDefaults: vi.fn(), setRunMode: vi.fn(),
    setModelContext: vi.fn(async (id, tokens) => {
      view = { ...view, models: view.models.map(row => row.id === id ? { ...row, context_tokens: tokens } : row) };
      return tokens;
    }),
  };
  render(<ModelPicker client={api} />);
  const edit = await screen.findByRole("button", { name: "Context length for Local Qwen" });
  expect(screen.queryByRole("button", { name: "Context length for Hosted" })).toBeNull();
  fireEvent.click(edit);
  fireEvent.change(screen.getByRole("spinbutton"), { target: { value: "65536" } });
  fireEvent.click(screen.getByRole("button", { name: "Save context" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(view.models[0].context_tokens).toBe(65536);
  expect(api.listModels).toHaveBeenCalledTimes(2);
  expect(api.setRunModel).not.toHaveBeenCalled(); expect(api.removeModel).not.toHaveBeenCalled();
  expect(view.pinned).toBe(model.id);
});
