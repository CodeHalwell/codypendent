import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Files } from "../src/components/workbench/Files.js";
import { canCloseWorkbench } from "../src/components/workbench/editorGuard.js";
import { moveTab } from "../src/components/workbench/editorNavigation.js";
import type { Snapshot } from "../src/components/workbench/useBuffers.js";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
const ide = { explorer: true, onToggleExplorer: vi.fn(), onAsk: vi.fn(), onLocation: vi.fn() };
let docs: Record<string, string>;
let waiting: Promise<void> | undefined;
let backups: Snapshot[] | undefined;
let suggest: () => Promise<string>;

beforeEach(() => {
  window.__CODY_WORKBENCH_PAGE__ = "page";
  localStorage.clear();
  docs = { "a.ts": "one\r\ntwo", "b.ts": "other", ".env": "do not retain" };
  waiting = undefined;
  backups = undefined;
  suggest = async () => "correct + 7";
  invoke.mockReset().mockImplementation(async (name, args) => {
    const { path, expected, text, request } = args;
    if (name === "workspace_recovery") {
      if (request.action === "enable") backups = [];
      if (request.action === "forget") backups = undefined;
      if (request.action === "write") backups = request.drafts;
      return { enabled: !!backups, drafts: backups ?? [] };
    }
    if (name === "workspace_changes" || name === "workspace_folders") return [];
    if (name === "workspace_list_files") return { entries: Object.keys(docs).map(name => ({ name, directory: false })) };
    if (name === "workspace_media") return { mime: "image/png", pages: 2, encoded: args.page === 1 ? "one" : "two" };
    if (name === "workspace_read_file") return { text: docs[path], truncated: false };
    if (name === "workspace_save_file") {
      await waiting;
      if (expected !== docs[path]) throw Error("File changed on disk");
      docs[path] = text;
    }
    if (name === "editor_models") return ["fixture-local"];
    if (name === "editor_suggest") return suggest();
  });
});
afterEach(() => { delete window.__CODY_WORKBENCH_PAGE__; localStorage.clear(); });

const open = () => render(<Files repository="/repo" active ide={ide}/>);
const click = (name: string) => fireEvent.click(screen.getByRole("button", { name }));
const toggle = (name: string) => fireEvent.click(screen.getByRole("checkbox", { name }));
const area = (name: string) => screen.findByLabelText<HTMLTextAreaElement>("Edit " + name);
const preview = (name: string) => screen.findByLabelText<HTMLTextAreaElement>("Read-only preview of " + name);
const type = (editor: HTMLElement, value: string) => fireEvent.input(editor, { data: value.at(-1), target: { value } });

async function start() {
  const view = open();
  fireEvent.click(await screen.findByRole("button", { name: "a.ts" }));
  await preview("a.ts");
  click("Editor tools");
  toggle("Open for editing");
  return view;
}

it("saves two drafts, keeps failed edits in the original tab, and guards an inactive draft", async () => {
  await start();
  click("Editor tools");
  type(await area("a.ts"), "revised\nword");
  click("b.ts");
  type(await area("b.ts"), "updated");
  docs["a.ts"] = "external";
  click("Save all modified files");
  await waitFor(() => expect(docs["b.ts"]).toBe("updated"));
  expect(docs["a.ts"]).toBe("external");
  act(() => { expect(canCloseWorkbench()).toBe(false); });
  await screen.findByText("Discard unsaved edits?");
  expect((await area("a.ts")).value).toBe("revised\nword");
  await screen.findByText("Error: File changed on disk");
  click("Discard");
  expect(canCloseWorkbench()).toBe(true);
});

it("remembers the exact position through back, forward and tab reordering", async () => {
  await start();
  const one = await area("a.ts");
  one.setSelectionRange(5, 5);
  click("b.ts");
  const two = await area("b.ts");
  two.setSelectionRange(2, 2);
  click("Navigate back");
  expect((await area("a.ts")).selectionStart).toBe(5);
  click("Navigate forward");
  expect((await area("b.ts")).selectionStart).toBe(2);
  expect(moveTab(["a", "b", "c"], "c", "a")).toEqual(["c", "a", "b"]);
  expect(moveTab(["a", "b"], "missing", "a")).toEqual(["a", "b"]);
});

it("excludes sensitive files from opt-in recovery, restores prior drafts on relaunch, and clears on request", async () => {
  const view = await start();
  toggle("Keep drafts and history");
  await waitFor(() => expect(backups).toEqual([]));
  type(await area("a.ts"), "unsaved\nrevision");
  click(".env");
  type(await area(".env"), "untracked");
  await waitFor(() => expect(backups).toEqual([{ path: "a.ts", expected: docs["a.ts"], text: "unsaved\r\nrevision" }]));
  expect(JSON.stringify(localStorage)).not.toContain("unsaved");
  view.unmount();
  open();
  await screen.findByText(/Recovered draft/);
  expect((await area("a.ts")).value).toBe("unsaved\nrevision");
  click("Editor tools");
  toggle("Keep drafts and history");
  expect(backups).toHaveLength(1);
  click("Delete copies");
  await waitFor(() => expect(backups).toBeUndefined());
  expect(docs["a.ts"]).toBe("one\r\ntwo");
});

it("auto-saves typed edits with the original line endings and clears session-only options", async () => {
  const view = await start();
  toggle("Auto-save this session");
  type(await area("a.ts"), "first\nsecond");
  await waitFor(() => expect(docs["a.ts"]).toBe("first\r\nsecond"), { timeout: 3000 });
  expect((await area("a.ts")).value).toBe("first\nsecond");
  view.unmount();
  open();
  fireEvent.click(await screen.findByRole("button", { name: "a.ts" }));
  await area("a.ts");
  click("Editor tools");
  expect(screen.getByRole<HTMLInputElement>("checkbox", { name: "Auto-save this session" }).checked).toBe(false);
});

async function predictions() {
  await start();
  await screen.findByRole("option", { name: "fixture-local" });
  fireEvent.change(screen.getByLabelText("Predict while typing"), { target: { value: "fixture-local" } });
  click("Editor tools");
  return area("a.ts");
}

it("requests an opted-in local prediction on input and accepts only one word", async () => {
  const file = await predictions();
  expect(invoke.mock.calls.some(([name]) => name === "editor_suggest")).toBe(false);
  type(file, "const answer = ");
  await screen.findByLabelText("Local prediction", {}, { timeout: 2200 });
  expect(invoke).toHaveBeenCalledWith("editor_suggest", expect.objectContaining({
    repository: "/repo", request: expect.objectContaining({ before: file.value, task: "complete", model: "fixture-local" }),
  }));
  fireEvent.keyDown(file, { key: "ArrowRight", ctrlKey: true });
  expect(file.value).toBe("const answer = correct");
  expect(docs["a.ts"]).toBe("one\r\ntwo");
});

it("discards a stale prediction when the caret moves", async () => {
  const file = await predictions();
  let finish: ((value: string) => void) | undefined;
  suggest = () => new Promise(resolve => { finish = resolve; });
  type(file, "const total = ");
  await waitFor(() => expect(finish).toBeDefined(), { timeout: 1800 });
  file.setSelectionRange(3, 3);
  fireEvent.select(file);
  await act(async () => finish!("late result"));
  expect(screen.queryByLabelText("Local prediction")).toBeNull();
  expect(file.value).toBe("const total = ");
});

it("previews live Markdown drafts without loading links or executing HTML", async () => {
  docs["note.md"] = "# Local heading\n\n![example](https://example.invalid/path) <script>alert(1)</script>";
  open();
  fireEvent.click(await screen.findByRole("button", { name: "note.md" }));
  await preview("note.md");
  click("Show Markdown preview");
  const rendered = screen.getByRole("article", { name: "Markdown preview" });
  expect(rendered.textContent).toContain("Local heading");
  expect(rendered.querySelector("script,img,iframe,a")).toBeNull();
  click("Edit file");
  type(await area("note.md"), "# New heading");
  await waitFor(() => expect(rendered.textContent).toContain("New heading"));
  expect(docs["note.md"]).toContain("Local heading");
});

it("requests bounded raster pages through the current workspace", async () => {
  docs["paper.pdf"] = "";
  open();
  fireEvent.click(await screen.findByRole("button", { name: "paper.pdf" }));
  const image = await screen.findByRole("img", { name: "paper.pdf" });
  expect(image.getAttribute("src")).toBe("data:image/png;base64,one");
  click("Next page");
  await waitFor(() => expect(screen.getByRole("img", { name: "paper.pdf" }).getAttribute("src")).toBe("data:image/png;base64,two"));
  expect(invoke).toHaveBeenCalledWith("workspace_media", { repository: "/repo", path: "paper.pdf", page: 2, pageKey: "page" });
  expect(screen.queryByRole("button", { name: "Edit file" })).toBeNull();
});

it("preserves typing during background saves and rebases the next write", async () => {
  let release!: () => void;
  waiting = new Promise(resolve => { release = resolve; });
  await start();
  toggle("Auto-save this session");
  type(await area("a.ts"), "first");
  await screen.findByText("Saving…", {}, { timeout: 3000 });
  type(await area("a.ts"), "first + more");
  await act(async () => release());
  expect((await area("a.ts")).value).toBe("first + more");
  expect(docs["a.ts"]).toBe("first");
  click("Save");
  await waitFor(() => expect(docs["a.ts"]).toBe("first + more"));
});

it("drops a tab below, resizes and switches editors, and restores only allowed open tabs on relaunch", async () => {
  const view = open();
  fireEvent.click(await screen.findByRole("button", { name: ".env" }));
  click("a.ts");
  click("b.ts");
  await preview("b.ts");
  const drag = screen.getByRole("button", { name: "Open a.ts" });
  const dataTransfer = { setData: vi.fn() };
  fireEvent.dragStart(drag, { dataTransfer });
  fireEvent.drop(screen.getByText("Split below"), { dataTransfer });
  fireEvent.dragEnd(drag);
  const first = await preview("b.ts");
  const second = await preview("a.ts");
  const divider = screen.getByRole("separator", { name: "Resize editors" });
  expect(divider.getAttribute("aria-orientation")).toBe("horizontal");
  fireEvent.keyDown(divider, { key: "ArrowDown", shiftKey: true });
  expect(divider.getAttribute("aria-valuenow")).toBe("60");
  fireEvent.keyDown(first, { key: "2", metaKey: true });
  expect(document.activeElement).toBe(second);
  fireEvent.keyDown(second, { key: "F6" });
  expect(document.activeElement).toBe(first);
  click("Editor layout");
  toggle("Remember open tabs");
  view.unmount();
  open();
  await preview("b.ts");
  await preview("a.ts");
  const restored = screen.getByRole("separator", { name: "Resize editors" });
  expect(restored.getAttribute("aria-valuenow")).toBe("60");
  expect(restored.getAttribute("aria-orientation")).toBe("horizontal");
  expect(screen.queryByRole("button", { name: "Open .env" })).toBeNull();
  fireEvent.doubleClick(restored);
  expect(restored.getAttribute("aria-valuenow")).toBe("50");
  click("Editor layout");
  click("Swap editors");
  expect(screen.getByLabelText<HTMLSelectElement>("Split file").value).toBe("b.ts");
});

it("splits a single document into resizable linked panes by keyboard", async () => {
  open();
  fireEvent.click(await screen.findByRole("button", { name: "a.ts" }));
  fireEvent.keyDown(await preview("a.ts"), { key: "\\", ctrlKey: true });
  const linked = await preview("a.ts (split)");
  const first = await preview("a.ts");
  fireEvent.keyDown(first, { key: "2", ctrlKey: true });
  expect(document.activeElement).toBe(linked);
  const divider = screen.getByRole("separator", { name: "Resize editors" });
  fireEvent.keyDown(divider, { key: "ArrowLeft" });
  expect(divider.getAttribute("aria-valuenow")).toBe("48");
  fireEvent.keyDown(linked, { key: "\\", ctrlKey: true });
  expect(screen.queryByRole("separator", { name: "Resize editors" })).toBeNull();
});

it("validates stored relative tab names and clears the layout on opt-out", async () => {
  const key = "codypendent.tabs./repo";
  localStorage.setItem(key, JSON.stringify({
    tabs: ["/root", "../escape", "a.ts", ".env", "one//two", "abc\\file", null],
    path: "../escape", pinned: ".env", split: true, geometry: { ratio: 125, direction: "bad" },
  }));
  open();
  await preview("a.ts");
  expect(screen.getByRole("separator", { name: "Resize editors" }).getAttribute("aria-valuenow")).toBe("80");
  expect(JSON.parse(localStorage.getItem(key)!).tabs).toEqual(["a.ts"]);
  expect(invoke.mock.calls.filter(([command]) => command === "workspace_read_file").every(([, request]) => request.path === "a.ts")).toBe(true);
  click("Editor layout");
  toggle("Remember open tabs");
  expect(localStorage.getItem(key)).toBeNull();
});

it("indexes scoped editor drafts locally only after opt-in, suppresses model and chat export, and invalidates on typing", async () => {
  const { Everywhere } = await import("../src/components/workbench/Everywhere.js");
  const view = await start();
  click("Editor tools");
  type(await area("a.ts"), "const localOnly = 1;");
  click("b.ts");
  type(await area("b.ts"), "excluded by filename filter");
  click(".env");
  type(await area(".env"), "sensitive local edit");
  const request = { ask: vi.fn(), close: vi.fn(), run: vi.fn(), open: vi.fn() };
  const dialog = render(<Everywhere discover {...request} repository="/repo" entries={[]}/>);
  const field = screen.getByRole("searchbox");
  fireEvent.change(field, { target: { value: "local" } });
  await screen.findByText(/1 hidden or sensitive excluded/);
  const site = { name: "localOnly", path: "a.ts", line: 1, kind: "const" };
  const reply = {
    result: { entries: [{ site, links: [], reasons: ["identifier"] }], total: 1 },
    scan: { files: 2, symbols: 1, reused: 0, snapshot: "hash" },
  };
  invoke.mockResolvedValueOnce(reply);
  fireEvent.keyDown(field, { key: "Enter" });
  await screen.findByText("Add evidence to chat");
  const saved = invoke.mock.calls.find(([name]) => name === "workspace_discover");
  expect(saved?.[1]).not.toHaveProperty("buffers");
  fireEvent.change(screen.getByLabelText("Limit to folder or file"), { target: { value: "a.ts" } });
  toggle("Local semantic search");
  toggle("Keep index on this Mac");
  toggle("Include unsaved edits");
  invoke.mockResolvedValueOnce({ ...reply, scan: { ...reply.scan, buffers: 1, buffer_paths: ["a.ts"] } });
  fireEvent.keyDown(field, { key: "Enter" });
  await screen.findByText("1 unsaved file used");
  expect(invoke).toHaveBeenCalledWith("workspace_discover", expect.objectContaining({
    buffers: [{ path: "a.ts", text: "const localOnly = 1;" }], persistent: false, semantic: false, repository: "/repo",
  }));
  expect(screen.queryByText("Add evidence to chat")).toBeNull();
  expect(screen.queryByText("Trace calls from here")).toBeNull();
  expect(JSON.stringify(localStorage)).not.toContain("localOnly");
  expect(request.ask).not.toHaveBeenCalled();
  click("Open a.ts");
  type(await area("a.ts"), "const localOnly = 2;");
  expect(screen.queryByText("1 unsaved file used")).toBeNull();
  dialog.unmount();
  view.unmount();
});
