import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Files } from "../src/components/workbench/Files.js";
import { offsetAt, positionAt, complete } from "../src/components/workbench/language/suggestions.js";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke, Channel: class {} }));
const ide = {
  explorer: true, onToggleExplorer: vi.fn(), onAsk: vi.fn(), onLocation: vi.fn(),
  onProblems: vi.fn(), showProblems: vi.fn(),
};
const py = { id: "pyright", name: "Python · Pyright", available: true, languages: ["python"], binary: "pyright-langserver", source: "bundled" };
let changes: unknown[];
let notify: (value: unknown) => void;
const opened = () => invoke.mock.calls.filter(([cmd]) => cmd === "lsp_open");
const first = "print(greet())\n";
beforeEach(() => {
  changes = [];
  window.__CODY_WORKBENCH_PAGE__ = "fixture";
  vi.clearAllMocks();
  invoke.mockImplementation(async (cmd, args) => {
    switch (cmd) {
      case "workspace_list_files": return { entries: ["hello.py", "greet.py", "large.py", "guide.md"].map(name => ({ name, directory: false })) };
      case "workspace_read_file": return { text: args.path === "greet.py" ? "# hello\ndef greet():\n    return 'world'" : first, truncated: args.path === "large.py" };
      case "workspace_changes": return [];
      case "lsp_catalog": return {
        configPath: "/user/language-servers.json",
        servers: [{ ...py, matches: args.path.endsWith(".py"), languageId: "python" },
          { ...py, id: "ruby", name: "Ruby LSP", matches: false, languages: ["ruby"], available: false, source: null, install: "gem install ruby-lsp" }],
      };
      case "lsp_open":
        notify = args.events.onmessage;
        return { capabilities: ["definition", "references", "hover", "completion", "symbols"] };
      case "lsp_change": changes.push(args); return;
      case "lsp_request":
        if (args.kind === "hover") return "<img src=x> function greet";
        if (args.kind === "completion") return [{ label: "print", insertText: "print", start: 0, end: 3 }];
        if (args.kind === "symbols") return [{ path: args.path, line: 0, character: 1, name: "Server symbol" }];
        return [{ path: "greet.py", line: 1, character: 4 }];
    }
  });
});
afterEach(() => { delete window.__CODY_WORKBENCH_PAGE__; });
function click(name: string) { fireEvent.click(screen.getByRole("button", { name })); }
async function start() {
  const app = render(<Files active ide={ide} repository="/one" />);
  fireEvent.click(await screen.findByText("hello.py"));
  await screen.findByLabelText("Read-only preview of hello.py");
  click("Language servers");
  expect(opened()).toHaveLength(0);
  fireEvent.click(await screen.findByText("Enable for workspace"));
  await screen.findByLabelText("Quick info");
  return app;
}
it("keeps language processes opt-in per repository and prevents truncated previews being analysed", async () => {
  const app = await start();
  expect(opened()[0][1]).toMatchObject({ path: "hello.py", version: 1, text: first, server: "pyright" });
  const { id } = opened()[0][1];
  click("large.py");
  await screen.findByText(/512 KB/);
  expect(invoke).toHaveBeenCalledWith("lsp_close", { id, pageKey: "fixture" });
  app.rerender(<Files active ide={ide} repository="/next" />);
  fireEvent.click(await screen.findByText("hello.py"));
  await screen.findByLabelText("Read-only preview of hello.py");
  click("Language servers");
  await screen.findByText("Enable for workspace");
  expect(opened()).toHaveLength(1);
  fireEvent.change(screen.getByLabelText("Find a language server"), { target: { value: "ruby" } });
  expect(screen.getByText("gem install ruby-lsp")).toBeTruthy();
  expect(screen.queryByText("Python · Pyright")).toBeNull();
});
it("opens definitions in a new tab at the correct UTF-16 position and renders hover as text", async () => {
  await start();
  const area = screen.getByLabelText<HTMLTextAreaElement>("Read-only preview of hello.py");
  area.setSelectionRange(6, 6);
  fireEvent.keyDown(area, { key: "i", ctrlKey: true });
  expect((await screen.findByText("<img src=x> function greet")).querySelector("img")).toBeNull();
  fireEvent.keyDown(area, { key: "F12" });
  const target = await screen.findByLabelText<HTMLTextAreaElement>("Read-only preview of greet.py");
  await waitFor(() => expect(target.selectionStart).toBe(12));
  expect(screen.getByLabelText("Open hello.py")).toBeTruthy();
  expect(opened().map(([,args]) => args.text)).toEqual([first, target.value]);
});
it("keeps a live session through edits and uses only matching diagnostic versions and explicit completion edits", async () => {
  await start();
  click("Edit file");
  const area = screen.getByLabelText<HTMLTextAreaElement>("Edit hello.py");
  fireEvent.change(area, { target: { value: "pri(42)" } });
  area.setSelectionRange(3, 3);
  fireEvent.keyDown(area, { key: " ", code: "Space", ctrlKey: true });
  const option = await screen.findByRole("option");
  expect(option.textContent).toBe("print");
  expect(changes).toMatchObject([{ text: "pri(42)", version: 2 }]);
  expect(opened()).toHaveLength(1);
  const items = [{ line: 0, character: 0, message: "Unknown name", severity: 1 }];
  act(() => notify({ type: "diagnostics", version: 1, items }));
  expect(screen.queryByLabelText("Show file problems")).toBeNull();
  act(() => notify({ type: "diagnostics", version: 2, items }));
  click("Show file problems");
  expect(ide.showProblems).toHaveBeenCalled();
  fireEvent.keyDown(area, { key: "Enter" });
  expect(area.value).toBe("print(42)");
  expect(screen.queryByLabelText("Show file problems")).toBeNull();
  fireEvent.keyDown(area, { key: "F12" });
  await screen.findByLabelText("Read-only preview of greet.py");
  click("Close hello.py");
  await screen.findByText("Discard unsaved edits?");
  expect(screen.getByLabelText<HTMLTextAreaElement>("Edit hello.py").value).toBe("print(42)");
});
it("keeps positions and completion edits in UTF-16 and refuses out-of-bounds ranges", () => {
  const value = "🐍\n🐍.ca";
  expect(positionAt(value, value.length)).toEqual({ line: 1, character: 5 });
  expect(offsetAt(value, { line: 1, character: 5 })).toBe(value.length);
  const item = { label: "call", insertText: "call", start: -20, end: 500 };
  expect(complete(value, value.length, item)).toEqual({ value: "🐍\n🐍.call", caret: value.length + 2 });
});

it("finds text and jumps to lines without changing the open document", async () => {
  await start();
  const area = screen.getByLabelText<HTMLTextAreaElement>("Read-only preview of hello.py");
  fireEvent.keyDown(area, { key: "f", metaKey: true });
  const search = screen.getByRole("textbox", { name: "Find in file" });
  fireEvent.change(search, { target: { value: "greet" } });
  fireEvent.keyDown(search, { key: "Enter" });
  expect(area.value.slice(area.selectionStart, area.selectionEnd)).toBe("greet");
  fireEvent.keyDown(search, { key: "Escape" });
  fireEvent.keyDown(area, { key: "g", ctrlKey: true });
  const line = screen.getByRole("textbox", { name: "Go to line" });
  fireEvent.change(line, { target: { value: "1:3" } });
  fireEvent.keyDown(line, { key: "Enter" });
  expect(area.selectionStart).toBe(2);
  expect(area.value).toBe(first);
  expect(changes).toHaveLength(0);
});

it("shows outline symbols and references, dismisses results and stops the server on request", async () => {
  await start();
  fireEvent.click(screen.getByText("Outline"));
  expect(await screen.findByText("Server symbol")).toBeTruthy();
  const area = screen.getByLabelText<HTMLTextAreaElement>("Read-only preview of hello.py");
  fireEvent.keyDown(area, { key: "F12", shiftKey: true });
  expect((await screen.findByRole("listbox")).textContent).toContain("greet.py");
  fireEvent.keyDown(area, { key: "Escape" });
  expect(screen.queryByRole("listbox")).toBeNull();
  click("Language servers");
  click("Turn off for workspace");
  expect(invoke).toHaveBeenCalledWith("lsp_close", { id: opened()[0][1].id, pageKey: "fixture" });
  expect(screen.queryByLabelText("Quick info")).toBeNull();
});
