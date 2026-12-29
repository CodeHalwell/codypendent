import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import "../src/components/workbench/FileIcon.js";
import { App } from "../src/App.js";
import { changeRange } from "../src/components/workbench/Chronicle.js";
import { bindShortcut } from "../src/components/workbench/keyBindings.js";
import type { DesktopTransport } from "../src/transport.js";
import { ContinuityTransport } from "./fixtures/ContinuityTransport.js";

const native = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", async original => ({
  ...await original<typeof import("@tauri-apps/api/core")>(),
  invoke: native,
}));
vi.mock("../src/components/workbench/Terminal.js", () => ({ Terminal: () => null }));

class Project extends ContinuityTransport {
  async currentRepository() { return { path: "/fixture/main", name: "main" }; }
}

async function open() {
  const transport = new Project() as unknown as DesktopTransport;
  render(<App makeTransport={() => transport} />);
  await screen.findByLabelText("Repository: /fixture/main");
  await screen.findByLabelText("Toggle explorer");
}
function twice() {
  for (let i = 0; i < 2; ++i) {
    fireEvent.keyDown(window, { key: "Shift", shiftKey: true });
    fireEvent.keyUp(window, { key: "Shift" });
  }
}
const enter = (input: HTMLElement) => fireEvent.keyDown(input, { key: "Enter" });
const find = async (query: string) => {
  twice();
  const input = await screen.findByRole("combobox", { name: "Search Everywhere" });
  fireEvent.change(input, { target: { value: query } });
  return input;
};
const button = (name: string) => screen.findByRole("button", { name });

beforeEach(() => {
  localStorage.clear();
  window.__CODY_WORKBENCH_PAGE__ = "fixture";
  native.mockReset().mockImplementation(async (command: string, args: { repository: string }) => {
    switch (command) {
      case "workspace_folders": return args && "action" in args && args.action === "remove" ? [] : ["/fixture/extra"];
      case "workspace_file_index": return { paths: [args.repository.endsWith("extra") ? "answer.ts" : "readme.md"] };
      case "workspace_definitions": return { symbols: args.repository.endsWith("extra")
        ? [{ name: "Answer", kind: "class", path: "answer.ts", line: 1, character: 6 }] : [] };
      case "workspace_list_files": return { entries: [{ name: args.repository.endsWith("extra") ? "answer.ts" : "readme.md", directory: false }] };
      case "workspace_read_file": return { text: "hello\nclass Answer {}", truncated: false };
      case "editor_models": return ["local"];
      case "editor_suggest": return "example";
      case "workspace_history": return [{ at: 2010, text: "earlier" }];
      case "workspace_blame": return { author: "Alex", summary: "Refine", time: 1600000000, hash: "c2e1172a" };
      case "workspace_changes":
      case "agents_list": return [];
      case "list_models": return { models: [{ id: "fixture" }], pinned: "fixture" };
      default: return undefined;
    }
  });
});
afterEach(() => { delete window.__CODY_WORKBENCH_PAGE__; localStorage.clear(); });

it("jumps to the UTF-16 position of a class in a linked root and removes just its workspace link", async () => {
  await open();
  const input = await find("ans");
  fireEvent.keyDown(input, { key: "Tab" });
  fireEvent.keyDown(input, { key: "Tab" });
  expect((await button("Classes")).getAttribute("aria-pressed")).toBe("true");
  await within(screen.getByRole("listbox", { name: "Results" })).findByRole("option", { name: /Answer.*extra/ });
  enter(input);
  const code = await screen.findByLabelText<HTMLTextAreaElement>("Read-only preview of answer.ts");
  expect(code.selectionStart).toBe("hello\nclass ".length);
  expect(native).toHaveBeenCalledWith("workspace_read_file", expect.objectContaining({ repository: "/fixture/extra" }));
  fireEvent.click(await button("Remove folder from workspace /fixture/extra"));
  await screen.findByRole("button", { name: "readme.md" });
  expect(native).toHaveBeenCalledWith("workspace_folders", expect.objectContaining({ action: "remove", repository: "/fixture/main", path: "/fixture/extra" }));
});

it("shows inline blame and turns a revision into an unsaved draft, then uses guarded save", async () => {
  await open();
  const input = await find("readme.md");
  await within(screen.getByRole("listbox", { name: "Results" })).findByRole("option", { name: /readme\.md/ });
  enter(input);
  fireEvent.click(await button("Inline Git blame"));
  await screen.findByText(/Alex.*Refine/);
  fireEvent.click(await button("Local history"));
  const history = await screen.findByRole("dialog", { name: "Local history" });
  fireEvent.click(await within(history).findByText("Restore into editor"));
  expect((await screen.findByLabelText<HTMLTextAreaElement>("Edit readme.md")).value).toBe("earlier");
  expect(native.mock.calls.every(([name]) => name !== "workspace_save_file")).toBe(true);
  fireEvent.click(await button("Save"));
  await screen.findByText("Saved");
  expect(native).toHaveBeenCalledWith("workspace_save_file", expect.objectContaining({
    path: "readme.md", text: "earlier", expected: "hello\nclass Answer {}",
  }));
});

it("records and runs an alias, then opens Search Everywhere in Chat", async () => {
  await open();
  const input = await find("Customise shortcuts");
  await within(screen.getByRole("listbox", { name: "Results" })).findByRole("option", { name: /Customise shortcuts/ });
  enter(input);
  fireEvent.click(await button("Record shortcut for Search Everywhere"));
  const chord = { key: "g", code: "KeyG", altKey: true, ctrlKey: true };
  fireEvent.keyDown(window, chord);
  await screen.findByText("Ctrl+Alt+G");
  expect(() => bindShortcut("action:sidebar", "Ctrl+Alt+G", [])).toThrow(/in use/);
  expect(() => bindShortcut("action:sidebar", "Ctrl+Shift+Y", ["Ctrl+Shift+Y"])).toThrow(/in use/);
  fireEvent.keyDown(window, chord);
  const modal = await screen.findByRole("dialog", { name: "Search Everywhere" });
  fireEvent.keyDown(modal, { key: "Escape" });
  fireEvent.change(screen.getByLabelText("Desktop layout"), { target: { value: "classic" } });
  const search = await find("REST client");
  expect(await within(screen.getByRole("listbox", { name: "Results" })).findByRole("option", { name: /REST client/ })).toBeTruthy();
  enter(search);
  await screen.findByLabelText("Request URL");
  act(() => bindShortcut("editor:everywhere", "", []));
});

it("marks only the replaced range and handles deletion and trailing newlines", () => {
  expect(changeRange("a\nb\nc", "a\nc")).toEqual({ line: 2, from: ["b"], to: [] });
  expect(changeRange("a", "a\n")).toEqual({ line: 2, from: [], to: [""] });
});

it("uses the linked checkout for local suggestions and identifies it in chat drafts", async () => {
  await open();
  const input = await find("answer.ts");
  await screen.findByRole("option", { name: /answer\.ts.*extra/ });
  enter(input);
  const file = await screen.findByLabelText<HTMLTextAreaElement>("Read-only preview of answer.ts");
  expect(screen.queryByText(/0 of 0 detected/)).toBeNull();
  fireEvent.keyDown(file, { key: "F2" });
  await screen.findByText("Language servers run in the primary checkout.");
  fireEvent.click(await button("Close editor action"));
  fireEvent.keyDown(file, { code: "Backslash", key: "\\", altKey: true });
  fireEvent.click(await screen.findByText("Suggest completion"));
  await screen.findByLabelText("Suggested completion");
  expect(native).toHaveBeenCalledWith("editor_suggest", expect.objectContaining({ repository: "/fixture/extra" }));
  fireEvent.click(await button("Close editor action"));
  file.setSelectionRange(0, 5);
  fireEvent.select(file);
  fireEvent.click(await button("Ask agent"));
  await screen.findByDisplayValue(/linked checkout "extra".*answer\.ts:1.*> hello/s);
});

it("enters and exits Zen without remounting the active editor and avoids duplicate search rows", async () => {
  await open();
  const input = await find("readme.md");
  const option = () => screen.findByRole("option", {name:/readme\.md/});
  await option();
  fireEvent.click(await button("Code"));
  fireEvent.click(within(screen.getByRole("dialog", {name:"Search Everywhere"})).getByRole("button",{name:"Files"}));
  await option();
  expect(screen.getAllByRole("option", {name:/readme\.md/})).toHaveLength(1);
  enter(input);
  const preview = await screen.findByLabelText("Read-only preview of readme.md");
  const command = await find("Enter Zen mode");
  await screen.findByRole("option", {name:/Enter Zen mode/});
  enter(command);
  const exit = await button("Exit Zen mode");
  expect(await screen.findByLabelText("Read-only preview of readme.md")).toBe(preview);
  expect(screen.queryByRole("button", {name:"Show conversations"})).toBeNull();
  fireEvent.click(exit);
  expect(await screen.findByLabelText("Read-only preview of readme.md")).toBe(preview);
  await button("Show conversations");
});
