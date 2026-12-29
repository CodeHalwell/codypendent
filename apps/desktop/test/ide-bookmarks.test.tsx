import { fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Files } from "../src/components/workbench/Files.js";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

const ide = { explorer: true, onToggleExplorer: vi.fn(), onAsk: vi.fn(), onLocation: vi.fn() };
const files = (repository = "/repo") => <Files repository={repository} ide={ide} active />;
const storage = "codypendent.bookmarks:/repo";
const text = "first\nprivate material\nlast";
const click = (label: string) => fireEvent.click(screen.getByLabelText(label));
const preview = (path: string) => screen.findByLabelText<HTMLTextAreaElement>("Read-only preview of " + path);
async function select(path: string) {
  fireEvent.click(await screen.findByRole("button", { name: path }));
  return preview(path);
}

beforeEach(() => {
  window.__CODY_WORKBENCH_PAGE__ = "page";
  invoke.mockImplementation(async command => {
    if (command === "workspace_changes") return [];
    if (command === "workspace_list_files") {
      return { entries: ["one.ts", "two.ts"].map(name => ({ name, directory: false })) };
    }
    if (command === "workspace_read_file") return { text, truncated: false };
  });
});
afterEach(() => {
  localStorage.clear();
  delete window.__CODY_WORKBENCH_PAGE__;
});

it("stores only a file and line per checkout and reopens the location after a remount", async () => {
  const view = render(files());
  const editor = await select("one.ts");
  editor.setSelectionRange(7, text.length, "backward");
  fireEvent.keyDown(editor, { key: "F11" });
  expect(JSON.parse(localStorage.getItem(storage)!)).toEqual([{ path: "one.ts", line: 1 }]);
  expect(view.container.querySelector('[data-bookmarked="true"]')?.textContent).toBe("2");
  view.rerender(files("/elsewhere"));
  expect(screen.queryByLabelText("Go to bookmark one.ts:2")).toBeNull();
  view.rerender(files());
  click("Go to bookmark one.ts:2");
  expect((await preview("one.ts")).selectionStart).toBe(text.indexOf("private"));
  click("Remove bookmark one.ts:2");
  expect(localStorage.getItem(storage)).toBeNull();
  expect(screen.queryByText("Bookmarks")).toBeNull();
});

it("cycles in both directions across files and keeps dirty editor guards", async () => {
  render(files());
  const one = await select("one.ts");
  one.setSelectionRange(7, 7);
  click("Toggle line bookmark");
  const two = await select("two.ts");
  two.setSelectionRange(text.length, text.length);
  click("Toggle line bookmark");
  fireEvent.keyDown(two, { key: "F11", shiftKey: true });
  const again = await preview("one.ts");
  expect(again.selectionStart).toBe(text.indexOf("private"));
  fireEvent.keyDown(again, { key: "F11", altKey: true });
  expect((await preview("two.ts")).selectionStart).toBe(text.indexOf("last"));
  fireEvent.click(screen.getByText("Edit file"));
  const edit = await screen.findByLabelText<HTMLTextAreaElement>("Edit two.ts");
  fireEvent.change(edit, { target: { value: "my draft" } });
  click("Go to bookmark one.ts:2");
  await preview("one.ts");
  click("Close two.ts");
  await screen.findByText("Discard unsaved edits?");
  expect(screen.getByLabelText<HTMLTextAreaElement>("Edit two.ts").value).toBe("my draft");
});

it("ignores invalid stored locations, repeated keys and unrelated fields", async () => {
  localStorage.setItem(storage, JSON.stringify([null, { path: "../secret", line: 0 }, { path: "x", line: -1 }]));
  render(files());
  const editor = await select("one.ts");
  fireEvent.keyDown(editor, { key: "F11", repeat: true });
  fireEvent.keyDown(screen.getByLabelText("Toggle line bookmark"), { key: "F11" });
  expect(screen.queryByText("Bookmarks")).toBeNull();
  fireEvent.keyDown(editor, { key: "F11" });
  expect(screen.getByLabelText("Go to bookmark one.ts:1")).toBeTruthy();
  fireEvent.keyDown(editor, { key: "F11" });
  expect(screen.queryByText("Bookmarks")).toBeNull();
});

it("shows the CodeMirror gutter mark and leaves the second file alone", async () => {
  localStorage.setItem("codypendent.editor", JSON.stringify({ advanced: true, map: false }));
  const view = render(files());
  await select("one.ts");
  const editor = await select("two.ts");
  fireEvent.keyDown(editor, { key: "F11" });
  expect(view.container.querySelector(".cm-lineNumbers")?.textContent).toContain("◆ 1");
  fireEvent.click(screen.getByLabelText("Split editor"));
  fireEvent.change(screen.getByLabelText("Split file"), { target: { value: "one.ts" } });
  const peer = await preview("one.ts");
  expect(peer.closest(".wb-editor")?.querySelector(".cm-lineNumbers")?.textContent).not.toContain("◆");
  fireEvent.keyDown(peer, { key: "F11" });
  expect(JSON.parse(localStorage.getItem(storage)!)).toEqual([{ path: "two.ts", line: 0 }]);
});
