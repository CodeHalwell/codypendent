import { act, fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { Composer } from "../src/components/Composer.js";
import { RunModelPicker } from "../src/components/RunModelPicker.js";
import type { ModelRow, ModelsView } from "../src/components/localConfig.js";

function fixture(count = 2) {
  const models: ModelRow[] = Array.from({ length: count }, (_, index) => ({
    id: index === 0 ? "acp/claude-acp#sonnet" : `ollama/qwen3:${index}b`, provider: "acp",
    model: index === 0 ? "sonnet" : `qwen3:${index}b`, provider_id: null,
    base_url: "", context_tokens: 8192, key: { state: "missing" },
  }));
  const view: ModelsView = { models, configured: true, models_path: "/fixture/models.toml", warnings: [], pinned: models[0].id };
  return { view, client: { listModels: vi.fn().mockResolvedValue(view), setRunModel: vi.fn().mockResolvedValue(undefined) }, onPinned: vi.fn(), onManage: vi.fn() };
}

it("chooses the original model ID without leaving chat or changing a draft", async () => {
  const props = fixture();
  render(<Composer draft="Keep this draft" isRunning={true} canQueue onSend={vi.fn()}
    modelPicker={<RunModelPicker {...props} label="Claude · Sonnet" />} />);
  const trigger = screen.getByRole("button", { name: "Claude · Sonnet" });
  trigger.focus(); fireEvent.click(trigger);
  const search = await screen.findByRole("searchbox", { name: "Find a model" });
  await screen.findByRole("button", { name: "Use Claude · Sonnet" });
  expect(document.activeElement).toBe(search);
  fireEvent.change(search, { target: { value: "qwen3 1b" } });
  await act(async () => fireEvent.keyDown(search, { key: "Enter" }));
  expect(props.client.setRunModel).toHaveBeenCalledWith("ollama/qwen3:1b");
  expect(props.onPinned).toHaveBeenCalledWith("ollama/qwen3:1b");
  expect(props.onManage).not.toHaveBeenCalled();
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(screen.getByRole("textbox", { name: "Objective" })).toHaveProperty("value", "Keep this draft");
  expect(document.activeElement).toBe(trigger);
});

it("stages Hosted Auto by keyboard and allows a manual pin again", async () => {
  const props = fixture();
  render(<RunModelPicker {...props} label="Claude · Sonnet" />);
  fireEvent.click(screen.getByRole("button", { name: "Claude · Sonnet" }));
  const search = screen.getByRole("searchbox", { name: "Find a model" });
  expect(await screen.findByRole("button", { name: "Hosted Auto" })).toBeTruthy();
  fireEvent.change(search, { target: { value: "hosted auto" } });
  await act(async () => fireEvent.keyDown(search, { key: "Enter" }));
  expect(props.client.setRunModel).toHaveBeenCalledWith("hosted-auto");
  expect(props.onPinned).toHaveBeenCalledWith("hosted-auto");
  expect(screen.queryByRole("dialog")).toBeNull();

  props.view.pinned = "hosted-auto";
  fireEvent.click(screen.getByRole("button", { name: "Claude · Sonnet" }));
  expect((await screen.findByRole("button", { name: "Hosted Auto" })).getAttribute("aria-pressed")).toBe("true");
  await act(async () => fireEvent.click(screen.getByRole("button", { name: "Use Claude · Sonnet" })));
  expect(props.client.setRunModel).toHaveBeenLastCalledWith("acp/claude-acp#sonnet");
});

it("stages a configured Hosted Critique route from the normal model picker", async () => {
  const props = fixture();
  props.view.hosted_critique = { state: "unverified", detail: "Both providers are checked before the run starts" };
  render(<RunModelPicker {...props} label="Choose model" />);
  fireEvent.click(screen.getByRole("button", { name: "Choose model" }));
  await screen.findByRole("button", { name: "Hosted Critique" });
  const search = screen.getByRole("searchbox");
  fireEvent.change(search, { target: { value: "hosted critique" } });
  await act(async () => fireEvent.keyDown(search, { key: "Enter" }));
  expect(props.client.setRunModel).toHaveBeenCalledWith("hosted-critique");
  expect(props.onPinned).toHaveBeenCalledWith("hosted-critique");
});

it("keeps an unavailable Hosted Critique route disabled", async () => {
  const props = fixture();
  props.view.hosted_critique = { state: "unavailable", detail: "Critic credential is unavailable" };
  render(<RunModelPicker {...props} label="Choose model" />);
  fireEvent.click(screen.getByRole("button", { name: "Choose model" }));
  const unavailable = await screen.findByRole<HTMLButtonElement>("button", { name: "Hosted Critique" });
  expect(unavailable.disabled).toBe(true);
  expect(unavailable.textContent).toContain("Critic credential is unavailable");
  const search = screen.getByRole("searchbox");
  fireEvent.change(search, { target: { value: "hosted critique" } });
  await act(async () => fireEvent.keyDown(search, { key: "Enter" }));
  expect(props.client.setRunModel).not.toHaveBeenCalled();
});

it("retains the current choice when the shell refuses a model change", async () => {
  const props = fixture(); props.client.setRunModel.mockRejectedValue(new Error("Model was removed"));
  render(<RunModelPicker {...props} label="Claude · Sonnet" />);
  fireEvent.click(screen.getByRole("button", { name: "Claude · Sonnet" }));
  fireEvent.click(await screen.findByRole("button", { name: "Use Qwen3 · 1b" }));
  expect((await screen.findByRole("alert")).textContent).toContain("Model was removed");
  expect(props.onPinned).not.toHaveBeenCalled();
  expect(screen.getByRole("button", { name: "Use Claude · Sonnet" }).getAttribute("aria-pressed")).toBe("true");
});

it("bounds rendered choices while keeping every configured model searchable", async () => {
  const props = fixture(150);
  render(<RunModelPicker {...props} label="Claude · Sonnet" />);
  fireEvent.click(screen.getByRole("button", { name: "Claude · Sonnet" }));
  await screen.findByText("Showing 60 of 150 matches. Search to narrow the list.");
  expect(screen.getAllByRole("button", { name: /^Use / })).toHaveLength(60);
  const search = screen.getByRole("searchbox");
  fireEvent.change(search, { target: { value: "qwen3:149b" } });
  expect(await screen.findByRole("button", { name: "Use Qwen3 · 149b" })).toBeTruthy();
  fireEvent.keyDown(search, { key: "Escape" });
  expect(screen.queryByRole("dialog")).toBeNull();
});

it("shows failed configuration reads and offers model management", async () => {
  const props = fixture(); props.client.listModels.mockRejectedValue(new Error("Unreadable configuration"));
  render(<RunModelPicker {...props} label="Choose model" />);
  fireEvent.click(screen.getByRole("button", { name: "Choose model" }));
  expect((await screen.findByRole("alert")).textContent).toContain("Unreadable configuration");
  fireEvent.click(screen.getByRole("button", { name: "Manage models" }));
  expect(props.onManage).toHaveBeenCalledOnce();
});

it("keeps known choices and search on a failed catalog refresh, then accepts a newer revision", async () => {
  const props = fixture();
  const view = render(<RunModelPicker {...props} label="Choose model" catalogRevision={0} discoveryPending />);
  fireEvent.click(screen.getByTitle("Choose the model for your next run"));
  await screen.findByRole("button", { name: "Use Claude · Sonnet" });
  const search = screen.getByRole("searchbox");
  fireEvent.change(search, { target: { value: "sonnet" } });
  props.client.listModels.mockRejectedValueOnce(new Error("Catalog temporarily unreadable"));
  view.rerender(<RunModelPicker {...props} label="Choose model" catalogRevision={1} discoveryPending />);
  expect((await screen.findByRole("alert")).textContent).toContain("Showing the last loaded models");
  expect(screen.getByRole("button", { name: "Use Claude · Sonnet" })).toBeTruthy();
  expect(search).toHaveProperty("value", "sonnet");
  view.rerender(<RunModelPicker {...props} label="Choose model" catalogRevision={2} />);
  await act(async () => undefined);
  expect(screen.queryByRole("alert")).toBeNull();
  expect(screen.getByRole("button", { name: "Use Claude · Sonnet" })).toBeTruthy();
  expect(props.onPinned).not.toHaveBeenCalled();
});
