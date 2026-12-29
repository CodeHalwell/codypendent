import { createHash, webcrypto } from "node:crypto";
import { act, fireEvent, render, renderHook, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Files } from "../src/components/workbench/Files.js";
import { openFile } from "../src/components/workbench/openFile.js";
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { LanguageDescription, syntaxTree } from "@codemirror/language";
import { languages } from "@codemirror/language-data";
import { mapGutters, scopesAt } from "../src/components/workbench/language/stickyScopes.js";
import { context } from "../src/components/workbench/language/LocalAssistant.js";
import { useProjectEdits } from "../src/components/workbench/language/useProjectEdits.js";
import { applyEdits, inlineResult, prepareChanges, verifyRename, preview } from "../src/components/workbench/language/refactor.js";
import { canCloseWorkbench, guardEditor } from "../src/components/workbench/editorGuard.js";
import type { TranscriptItem } from "../src/types.js";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke, Channel: class {} }));
const ide = { explorer: true, onToggleExplorer: vi.fn(), onLocation: vi.fn(), onAsk: vi.fn(), sessionId: "test" };
const main = "const answer = 42;\r\nlog(answer);";
let sources: Record<string, string>;
const edit = (line: number, character: number, length: number, newText: string) => ({
  start: { line, character }, end: { line, character: character + length }, newText,
});

function saveBatch(files: { path: string; text: string; expected: string }[]) {
  for (const file of files) if (file.expected !== sources[file.path]) throw Error("Changed on disk");
  for (const file of files) sources[file.path] = file.text;
}

beforeEach(() => {
  window.__CODY_WORKBENCH_PAGE__ = "page";
  sources = { "main.ts": main, "log.ts": "log(answer);" };
  vi.clearAllMocks();
  invoke.mockImplementation(async (cmd, args) => {
    switch (cmd) {
      case "workspace_list_files": return { entries: Object.keys(sources).map(name => ({ name, directory: false })) };
      case "workspace_read_file": return { text: sources[args.path], truncated: false };
      case "workspace_changes": return [];
      case "workspace_save_file": sources[args.path] = args.text; return;
      case "workspace_save_batch": return saveBatch(args.files);
      case "lsp_catalog": return { servers: [{ name: "Typescript", id: "ts", languageId: "ts", languages: ["ts"], matches: true, available: true }] };
      case "editor_models": return ["local-coder"];
      case "editor_suggest": return args.request.task === "complete" ? " + 7" : "amount";
      case "lsp_open":
        args.events.onmessage({ type: "diagnostics", version: 1,
          items: [{ line: 0, character: 6, severity: 2, message: "Unused binding" }] });
        return { capabilities: ["rename", "preparerename", "format", "fixes", "hover", "refactor", "fixall", "rangeformat", "organizeimports", "addimports", "removeimports"] };
      case "lsp_request":
        if (args.kind === "preparerename") return true;
        if (args.kind === "refactor") return [{ title: "Extract constant", files: { "main.ts": [edit(0, 6, 6, "price")] } }];
        if (args.kind === "fixall") return [{ title: "Fix all", files: { "main.ts": [edit(0, 6, 6, "_answer")] } }];
        if (args.kind === "format") return [{ title: "Format document", files: { "main.ts": [edit(1, 0, 0, "  ")] } }];
        if (args.kind === "fixes") return [{ title: "Add missing import", files: { "main.ts": [edit(0, 0, 0, "import { log } from './log';\n")] } }];
        return [{ title: "Rename symbol", files: {
          "main.ts": [edit(1, 4, 6, args.newName), edit(0, 6, 6, args.newName)],
          "log.ts": [edit(0, 4, 6, args.newName)],
        } }];
    }
  });
});
afterEach(() => { delete window.__CODY_WORKBENCH_PAGE__; localStorage.clear(); });

const click = (name: string) => fireEvent.click(screen.getByRole("button", { name }));
const view = (transcript: TranscriptItem[] = []) => <Files active repository="/repo" ide={{ ...ide, transcript }}/>;

async function start() {
  render(view());
  fireEvent.click(await screen.findByText("main.ts"));
  const area = await screen.findByLabelText<HTMLTextAreaElement>("Read-only preview of main.ts");
  click("Language servers");
  fireEvent.click(await screen.findByText("Enable for workspace"));
  await screen.findByLabelText("Quick info");
  area.setSelectionRange(6, 12);
  fireEvent.select(area);
  return area;
}

async function rename() {
  fireEvent.keyDown(await start(), { key: "F2" });
  fireEvent.change(screen.getByLabelText("New symbol name"), { target: { value: "amount" } });
  click("Preview rename");
  const review = await screen.findByRole("dialog", { name: "Rename symbol" });
  await within(review).findByRole("button", { name: "Save changes to 2 files" });
  return review;
}

it("reviews a project rename and undoes both files together with exact CRLF bytes", async () => {
  const review = await rename();
  expect(sources["main.ts"]).toBe(main);
  expect(review.textContent).toContain("log.ts");
  click("Save changes to 2 files");
  await screen.findByLabelText("Undo project edit");
  expect(sources).toEqual({ "main.ts": main.replaceAll("answer", "amount"), "log.ts": "log(amount);" });
  click("Undo project edit");
  await waitFor(() => expect(sources["main.ts"]).toBe(main));
  expect(sources["log.ts"]).toBe("log(answer);");
});

it("retains the proposed diff if a checked file changed since review", async () => {
  await rename();
  sources["log.ts"] = "other edits";
  click("Save changes to 2 files");
  expect((await screen.findByRole("alert")).textContent).toContain("Changed on disk");
  expect(sources).toEqual({ "main.ts": main, "log.ts": "other edits" });
  expect(screen.queryByLabelText("Undo project edit")).toBeNull();
});

it.each(["format", "import"])("previews a %s and applies it to an unsaved draft", async method => {
  const input = await start();
  if (method === "format") {
    fireEvent.keyDown(input, { key: "F", altKey: true, shiftKey: true });
    click("Preview formatting");
  } else {
    fireEvent.keyDown(input, { key: ".", metaKey: true });
    click("Find quick fixes and imports");
    fireEvent.click(await screen.findByText("Add missing import"));
  }
  fireEvent.click(await screen.findByText("Apply to draft"));
  expect(screen.getByLabelText<HTMLTextAreaElement>("Edit main.ts").value)
    .toContain(method === "format" ? "\n  log(answer);" : "import { log }");
  expect(sources["main.ts"]).toBe(main);
  click("Save");
  await screen.findByText("Saved");
  expect(sources["main.ts"]).toContain("\r\n");
});

it("opens a pending file at the requested line and reviews the matching agent reply before saving", async () => {
  openFile("/repo", "main.ts", 2);
  const app = render(view());
  const area = await screen.findByLabelText<HTMLTextAreaElement>("Read-only preview of main.ts");
  await waitFor(() => expect(area.selectionStart).toBe(area.value.indexOf("log")));
  area.setSelectionRange(6, 12);
  fireEvent.select(area);
  fireEvent.keyDown(area, { key: "i", metaKey: true });
  fireEvent.change(screen.getByLabelText("Describe the edit"), { target: { value: "Use amount" } });
  click("Prepare chat draft");
  const prompt = ide.onAsk.mock.calls[0][0];
  expect(prompt).not.toContain("log(answer)");
  const marker = prompt.match(/<edit-[a-f0-9-]+>/)[0];
  const response = marker + "\namount\n" + marker.replace("<", "</");
  const user = { id: "question", runId: "r1", type: "user", text: prompt, timestamp: "" } as const;
  const other = { id: "other", runId: "r2", type: "assistant", text: response, timestamp: "" } as const;
  app.rerender(view([user, other]));
  expect(screen.getByRole<HTMLButtonElement>("button", { name: "Preview inline edit" }).disabled).toBe(true);
  app.rerender(view([user, other, { ...other, id: "reply", runId: "r1" }]));
  click("Preview inline edit");
  expect(screen.getByRole("region", { name: "Diff for main.ts" }).textContent).toContain("const amount");
  click("Apply to draft");
  expect(sources["main.ts"]).toBe(main);
  expect(screen.getByLabelText<HTMLTextAreaElement>("Edit main.ts").value).toBe("const amount = 42;\nlog(answer);");
  expect(inlineResult([], "test").code).toBeUndefined();
});

it("prevents invalid language server offsets, UTF-16 splits and overlaps", () => {
  expect(() => applyEdits("🚀", [edit(0, 1, 1, "a")])).toThrow(/Unicode/);
  expect(() => applyEdits("a", [edit(1, 0, 0, "b")])).toThrow(/past/);
  expect(() => applyEdits("abcd", [edit(0, 0, 3, ""), edit(0, 1, 1, "")])).toThrow(/overlap/);
});

it("keeps the close guard raised until both split drafts settle", () => {
  const first = guardEditor(vi.fn());
  const second = guardEditor(vi.fn());
  first();
  try { act(() => { expect(canCloseWorkbench()).toBe(false); }); } finally { second(); }
  expect(canCloseWorkbench()).toBe(true);
});

it("asks the language server before a rename and refuses inconsistent targets", async () => {
  const area = await start();
  sources["log.ts"] = "log(broken);";
  fireEvent.keyDown(area, { key: "F2" });
  fireEvent.change(screen.getByLabelText("New symbol name"), { target: { value: "amount" } });
  click("Preview rename");
  expect((await screen.findByRole("alert")).textContent).toContain("no longer matches");
  expect(invoke.mock.calls.filter(([cmd]) => cmd === "lsp_request").map(([, arg]) => arg.kind)).toEqual(["preparerename", "rename"]);
  expect(screen.queryByText(/Save changes to/)).toBeNull();
});

it("sends both selection ends and previews a refactor", async () => {
  fireEvent.keyDown(await start(), { key: "R", shiftKey: true, metaKey: true });
  click("Find refactorings");
  await screen.findByText("Apply to draft");
  expect(invoke).toHaveBeenCalledWith("lsp_request", expect.objectContaining({
    kind: "refactor", line: 0, character: 6, end: { line: 0, character: 12 },
  }));
  click("Apply to draft");
  expect(screen.getByLabelText<HTMLTextAreaElement>("Edit main.ts").value).toContain("const price");
});

it("creates an agent draft for one diagnostic and previews file-wide fixes separately", async () => {
  const area = await start();
  fireEvent.keyDown(area, { key: ".", metaKey: true });
  expect(ide.onAsk).not.toHaveBeenCalled();
  click("Prepare agent draft");
  expect(ide.onAsk).toHaveBeenCalledWith(expect.stringContaining("main.ts:1:7"));
  expect(ide.onAsk).toHaveBeenCalledWith(expect.stringContaining("Unused binding"));
  click("Editor tools");
  click("Fix all in file");
  click("Preview automatic fixes");
  fireEvent.click(await screen.findByText("Apply to draft"));
  expect(screen.getByLabelText<HTMLTextAreaElement>("Edit main.ts").value).toContain("const _answer");
  expect(sources["main.ts"]).toBe(main);
});

it.each(["complete", "edit", "fix"])("requests local %s only on demand, reviews it and leaves disk unchanged", async task => {
  const area = await start();
  if (task === "complete") {
    area.setSelectionRange(17, 17);
    fireEvent.select(area);
    fireEvent.keyDown(area, { key: "\\", code: "Backslash", altKey: true });
  } else if (task === "edit") {
    fireEvent.keyDown(area, { key: "i", metaKey: true });
    fireEvent.change(screen.getByLabelText("Describe the edit"), { target: { value: "Rename" } });
  } else fireEvent.keyDown(area, { key: ".", metaKey: true });
  const button = await screen.findByText("Suggest " + (task === "complete" ? "completion" : task));
  expect(invoke.mock.calls.some(([cmd]) => cmd === "editor_suggest")).toBe(false);
  fireEvent.click(button);
  await screen.findByText("Apply to draft");
  expect(invoke).toHaveBeenCalledWith("editor_suggest", expect.objectContaining({
    pageKey: "page", repository: "/repo", request: expect.objectContaining({
      task, model: "local-coder", selected: task === "complete" ? "" : task === "fix" ? "const answer = 42;" : "answer",
    }),
  }));
  expect(ide.onAsk).not.toHaveBeenCalled();
  click("Apply to draft");
  expect(screen.getByLabelText<HTMLTextAreaElement>("Edit main.ts").value).toContain(task === "complete" ? "42 + 7;" : "amount");
  expect(sources["main.ts"]).toBe(main);
});

it("bounds model context and avoids splitting surrogate pairs", () => {
  const prefix = "private" + "🚀" + "x".repeat(4095);
  const value = prefix + "y".repeat(2047) + "🚀" + "private";
  const payload = context({ path: "local/file.ts", value, from: prefix.length, to: prefix.length });
  expect(payload.before).toBe("x".repeat(4095));
  expect(payload.after).toBe("y".repeat(2047));
});

it("pins enclosing declarations and marks one-based minimap rows", async () => {
  const extension = await LanguageDescription.matchFilename(languages, "example.js")!.load();
  const doc = "class User {\n  name() {\n    return this.first;\n  }\n}\n";
  const state = EditorState.create({ doc, extensions: [extension] });
  expect(scopesAt(state, doc.indexOf("return")).map(row => row.number)).toEqual([1, 2]);
  expect(scopesAt(state, doc.length)).toEqual([]);
  const [warnings, marks] = mapGutters(new Map([[0, 1], [2, 2]]), new Set([4]));
  expect(Object.keys(warnings)).toEqual(["1", "3"]);
  expect(Object.keys(marks)).toEqual(["5"]);
});

it("extracts a JavaScript return value and rejects partial or conditionally executed selections", async () => {
  const { extractConstant } = await import("../src/components/workbench/language/extract.js");
  const selection = (value: string, text: string) => {
    const from = value.indexOf(text);
    return { path: "math.ts", from, to: from + text.length, value };
  };
  const value = "function cost() {\n  return price + tax;\n}";
  expect((await extractConstant(selection(value, "price + tax"), "total")).text)
    .toContain("  const total = price + tax;\n  return total;");
  expect((await extractConstant(selection("const cost = price + tax;", "price + tax"), "total")).text)
    .toBe("const total = price + tax;\nconst cost = total;");
  await expect(extractConstant(selection(value, "price"), "total")).rejects.toThrow(/complete/);
  await expect(extractConstant(selection(value, "price + tax"), "cost")).rejects.toThrow(/identifier/);
  await expect(extractConstant(selection("function f() {\nif (x) return load();\n}", "load()"), "data")).rejects.toThrow(/complete/);
});

function intercept(command: string, response: () => unknown) {
  const fallback = invoke.getMockImplementation()!;
  invoke.mockImplementation(async (cmd, args) => cmd === command ? response() : fallback(cmd, args));
}

it("stops at a refused prepareRename without requesting edits or saving files", async () => {
  const area = await start();
  intercept("lsp_request", () => false);
  area.setSelectionRange(8, 8);
  fireEvent.select(area);
  fireEvent.keyDown(area, { key: "F2" });
  const field = screen.getByLabelText<HTMLInputElement>("New symbol name");
  expect(field.value).toBe("answer");
  fireEvent.change(field, { target: { value: "amount" } });
  click("Preview rename");
  expect((await screen.findByRole("alert")).textContent).toContain("cannot rename");
  expect(invoke.mock.calls.filter(([cmd]) => cmd === "lsp_request").map(([, args]) => args.kind)).toEqual(["preparerename"]);
  expect(invoke.mock.calls.some(([cmd]) => cmd.startsWith("workspace_save"))).toBe(false);
  expect(screen.queryByText("Apply to draft")).toBeNull();
});

it("targets the selected diagnostic even when the cursor is on another line and a stale report arrives", async () => {
  const area = await start();
  const events = invoke.mock.calls.find(([cmd]) => cmd === "lsp_open")![1].events;
  act(() => {
    events.onmessage({ type: "diagnostics", version: 1, items: [
      { line: 0, character: 6, severity: 2, message: "Unused binding" },
      { line: 1, character: 2, severity: 1, message: "Unknown log" },
    ] });
    events.onmessage({ type: "diagnostics", version: 0, items: [] });
  });
  fireEvent.keyDown(area, { key: ".", metaKey: true });
  const diagnostic = screen.getByLabelText<HTMLSelectElement>("Diagnostic to fix");
  expect(diagnostic.selectedOptions[0].textContent).toContain("Unused binding");
  fireEvent.change(diagnostic, { target: { value: "1" } });
  expect(diagnostic.selectedOptions[0].textContent).toContain("Unknown log");
  click("Find quick fixes and imports");
  fireEvent.click(await screen.findByText("Add missing import"));
  await screen.findByText("Apply to draft");
  expect(invoke).toHaveBeenCalledWith("lsp_request", expect.objectContaining({ kind: "fixes", line: 1, character: 2 }));
  expect(invoke.mock.calls.some(([cmd]) => cmd === "editor_suggest")).toBe(false);
  expect(ide.onAsk).not.toHaveBeenCalled();
  click("Close editor action");
  expect(screen.queryByLabelText("Edit main.ts")).toBeNull();
  expect(sources["main.ts"]).toBe(main);
});

async function requestCompletion() {
  const area = await start();
  area.setSelectionRange(17, 17);
  fireEvent.select(area);
  fireEvent.keyDown(area, { code: "Backslash", key: "\\", altKey: true });
  fireEvent.click(await screen.findByText("Suggest completion"));
  return area;
}

it("accepts the previewed local completion with Tab and leaves the caret after the insertion", async () => {
  await requestCompletion();
  const apply = await screen.findByText("Apply to draft");
  expect(document.activeElement).toBe(apply);
  expect(screen.getByLabelText("Suggested completion").textContent).toBe(" + 7");
  fireEvent.keyDown(apply, { key: "Tab" });
  const draft = await screen.findByLabelText<HTMLTextAreaElement>("Edit main.ts");
  expect(draft.value).toBe("const answer = 42 + 7;\nlog(answer);");
  await waitFor(() => expect(draft.selectionStart).toBe(draft.value.indexOf(";")));
  expect(sources["main.ts"]).toBe(main);
});

it("invalidates an already rendered completion if the cursor moves before acceptance", async () => {
  const area = await requestCompletion();
  await screen.findByLabelText("Suggested completion");
  area.setSelectionRange(0, 0);
  fireEvent.select(area);
  expect((await screen.findByRole("alert")).textContent).toContain("start again");
  fireEvent.keyDown(screen.getByRole("dialog", { name: "AI completion" }), { key: "Tab" });
  expect(screen.queryByText("Apply to draft")).toBeNull();
  expect(screen.queryByLabelText("Edit main.ts")).toBeNull();
  expect(sources["main.ts"]).toBe(main);
});

it("discards a late local completion after the user dismisses the popup", async () => {
  let deliver!: (text: string) => void;
  const response = new Promise<string>(resolve => { deliver = resolve; });
  intercept("editor_suggest", () => response);
  const area = await requestCompletion();
  fireEvent.keyDown(screen.getByRole("dialog", { name: "AI completion" }), { key: "Escape" });
  await act(async () => { deliver(" + 9"); await response; });
  expect(screen.queryByLabelText("Suggested completion")).toBeNull();
  expect(screen.queryByLabelText("Edit main.ts")).toBeNull();
  expect(area.value).toBe(main.replace("\r\n", "\n"));
  expect(ide.onAsk).not.toHaveBeenCalled();
});

it("shows sticky declarations as the real advanced editor scrolls, jumps and switches them off", async () => {
  const doc = "class User {\n  name() {\n    return this.first;\n  }\n}\n";
  sources["main.ts"] = doc;
  localStorage.setItem("codypendent.editor", JSON.stringify({ advanced: true, map: false, sticky: true }));
  render(view());
  fireEvent.click(await screen.findByText("main.ts"));
  const content = await screen.findByLabelText("Read-only preview of main.ts");
  const editor = EditorView.findFromDOM(content)!;
  await waitFor(() => expect(syntaxTree(editor.state).topNode.name).toBe("Script"));
  expect(screen.queryByLabelText("Enclosing declarations")).toBeNull();
  editor.scrollDOM.scrollTop = editor.lineBlockAt(doc.indexOf("return")).top + editor.documentPadding.top + 1;
  fireEvent.scroll(editor.scrollDOM);
  const nav = await screen.findByLabelText("Enclosing declarations");
  expect(within(nav).getAllByRole("button").map(button => button.title)).toEqual(["Go to line 1", "Go to line 2"]);
  fireEvent.click(within(nav).getByTitle("Go to line 2"));
  expect(editor.state.selection.main.head).toBe(doc.indexOf("  name"));
  click("Editor tools");
  fireEvent.click(screen.getByLabelText("Sticky scroll"));
  expect(screen.queryByLabelText("Enclosing declarations")).toBeNull();
  expect(JSON.parse(localStorage.getItem("codypendent.editor")!).sticky).toBe(false);
});

it.each([
  ["Format selection", "Preview selection formatting", "rangeformat"],
  ["Organize imports", "Preview organized imports", "organizeimports"],
  ["Add missing imports", "Preview missing imports", "addimports"],
  ["Remove unused imports", "Preview unused imports", "removeimports"],
])("previews %s as a dedicated request and keeps the document untouched until approval", async (action, previewLabel, kind) => {
  await start();
  intercept("lsp_request", () => [{ title: "Safe text edit", files: { "main.ts": [edit(0, 6, 6, "value")] } }]);
  click("Editor tools");
  fireEvent.click(screen.getByRole("button", { name: new RegExp("^" + action) }));
  click(previewLabel);
  await screen.findByText("Apply to draft");
  expect(invoke).toHaveBeenCalledWith("lsp_request", expect.objectContaining({
    kind, line: 0, character: 6, end: kind === "rangeformat" ? { line: 0, character: 12 } : undefined,
  }));
  expect(screen.getByText("1 edit in 1 file")).toBeTruthy();
  click("Back to action");
  expect(screen.getByText(previewLabel)).toBeTruthy();
  expect(sources["main.ts"]).toBe(main);
  expect(invoke.mock.calls.some(([cmd]) => cmd.startsWith("workspace_save"))).toBe(false);
});

it("makes existing-name conflicts visible before saving a whole rename", async () => {
  sources["log.ts"] += "\nconst amount = 99;";
  const review = await rename();
  expect(review.textContent).toContain("3 edits in 2 files");
  expect(review.textContent).toContain("log.ts:2");
  const save = screen.getByRole<HTMLButtonElement>("button", { name: "Save changes to 2 files" });
  expect(save.disabled).toBe(true);
  fireEvent.click(screen.getByLabelText("I reviewed the existing name"));
  expect(save.disabled).toBe(false);
  click("Back to action");
  expect(screen.getByLabelText<HTMLInputElement>("New symbol name").value).toBe("amount");
  expect(sources["main.ts"]).toBe(main);
});

it("rejects stale server snapshots before rendering a proposal for another file", async ({ onTestFinished }) => {
  vi.stubGlobal("crypto", webcrypto);
  onTestFinished(() => { vi.unstubAllGlobals(); });
  const selection = { path: "main.ts", from: 6, to: 6, value: main };
  const choice = {
    title: "Fix",
    files: { "log.ts": [edit(0, 4, 6, "amount")] },
    snapshots: { "log.ts": createHash("sha256").update(sources["log.ts"]).digest("hex") },
  };
  expect((await prepareChanges("/repo", selection, choice))[0].text).toBe("log(amount);");
  sources["log.ts"] += "\nlog(2);";
  await expect(prepareChanges("/repo", selection, choice)).rejects.toThrow(/changed since/);
});

it("rejects partial-token renames, unrelated server edits and clipped changes", () => {
  const selection = { path: "main.ts", from: 7, to: 7, value: main };
  expect(() => applyEdits("answerCount", [edit(0, 0, 6, "amount")], "answer")).toThrow(/no longer matches/);
  expect(() => verifyRename(selection, { title: "Rename", files: { "main.ts": [edit(1, 4, 6, "amount")] } }, "amount")).toThrow(/skipped/);
  expect(() => verifyRename(selection, { title: "Rename", files: { "main.ts": [edit(0, 6, 6, "anything")] } }, "amount")).toThrow(/beyond/);
  expect(() => preview([{ path: "main.ts", text: "x".repeat(5000), expected: "a" }])).toThrow(/too long/);
});

it("reads live dirty paths just before a project write", async () => {
  const dirty = { current: new Set<string>() };
  const { result } = renderHook(() => useProjectEdits("/repo", dirty));
  const changes = [{ path: "log.ts", expected: "log(answer);", text: "log(amount);" }];
  expect(result.current.conflicts(changes)).toEqual([]);
  dirty.current.add("log.ts");
  await expect(result.current.write(changes)).rejects.toThrow(/log.ts/);
  expect(invoke.mock.calls.some(([cmd]) => cmd === "workspace_save_batch")).toBe(false);
});
