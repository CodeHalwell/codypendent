import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Files } from "../src/components/workbench/Files.js";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
const ide = { explorer: true, onToggleExplorer: vi.fn(), onAsk: vi.fn(), onLocation: vi.fn() };
const text = "z3  \r\na2\r\nz3\r\nend";

beforeEach(() => {
  window.__CODY_WORKBENCH_PAGE__ = "editor";
  localStorage.clear();
  localStorage.setItem("codypendent.editor", JSON.stringify({ map: false }));
  vi.clearAllMocks();
  invoke.mockImplementation(async name => {
    if (name === "workspace_changes") return [];
    if (name === "workspace_list_files") return { entries: [{ name: "example.txt", directory: false }] };
    if (name === "workspace_read_file") return { text, truncated: false };
  });
});
afterEach(() => { delete window.__CODY_WORKBENCH_PAGE__; });

function click(name: string, role = "button") {
  fireEvent.click(screen.getByRole(role, { name }));
}
async function show(editing: boolean) {
  render(<Files repository="/repo" ide={ide} active/>);
  fireEvent.click(await screen.findByRole("button", { name: "example.txt" }));
  await screen.findByLabelText("Read-only preview of example.txt");
  if (editing) click("Edit file");
  return screen.getByLabelText<HTMLTextAreaElement>((editing ? "Edit " : "Read-only preview of ") + "example.txt");
}
const filter = () => screen.getByRole("combobox", { name: "Filter editor actions" });

it("preserves the basic selection, filters by keyboard and saves sorted lines with original endings", async () => {
  const field = await show(true);
  field.setSelectionRange(0, 11);
  fireEvent.keyDown(field, { key: "F1" });
  click("Enable advanced editor");
  expect(document.activeElement).toBe(filter());
  fireEvent.change(filter(), { target: { value: "sort lines" } });
  fireEvent.keyDown(filter(), { key: "ArrowDown" });
  expect(screen.getByRole("option", { selected: true }).getAttribute("aria-label")).toContain("descending");
  fireEvent.keyDown(filter(), { key: "ArrowUp" });
  fireEvent.keyDown(filter(), { key: "Enter" });
  expect(document.activeElement).toBe(screen.getByLabelText("Edit example.txt"));
  click("Editor actions");
  click("Trim trailing whitespace", "option");
  click("Save");
  await screen.findByText("Saved");
  expect(invoke).toHaveBeenCalledWith("workspace_save_file", expect.objectContaining({
    expected: text, text: "a2\r\nz3\r\nz3\r\nend",
  }));
});

it("offers multi-selection in previews without write actions and restores focus on Escape", async () => {
  const field = await show(false);
  field.setSelectionRange(0, 2);
  click("Editor actions");
  click("Enable advanced editor");
  expect(screen.queryByRole("option", { name: "Delete line" })).toBeNull();
  click("Select all occurrences", "option");
  await waitFor(() => expect(ide.onLocation).toHaveBeenCalledWith(expect.stringContaining("2 selections")));
  click("Editor actions");
  fireEvent.keyDown(filter(), { key: "Escape" });
  expect(document.activeElement).toBe(screen.getByLabelText("Read-only preview of example.txt"));
  expect(invoke.mock.calls.some(([name]) => name === "workspace_save_file")).toBe(false);
});

it("keeps draft edits behind the save guard and reports invalid line actions", async () => {
  localStorage.setItem("codypendent.editor", JSON.stringify({ advanced: true, map: false }));
  await show(true);
  click("Editor actions");
  click("Sort selected lines ascending", "option");
  expect(screen.getByText(/unavailable here/)).toBeTruthy();
  click("Duplicate line down", "option");
  expect(screen.getByText("Unsaved edits")).toBeTruthy();
  click("Close example.txt");
  expect(screen.getByText("Discard unsaved edits?")).toBeTruthy();
  expect(invoke.mock.calls.some(([name]) => name === "workspace_save_file")).toBe(false);
});

it("moves a line, supports undo and leaves the file unchanged", async () => {
  localStorage.setItem("codypendent.editor", JSON.stringify({ advanced: true, map: false }));
  const field = await show(true);
  fireEvent.keyDown(field, { key: "F1" });
  click("Move line down", "option");
  expect(field.firstElementChild?.textContent).toBe("a2");
  fireEvent.keyDown(field, { key: "z", ctrlKey: true });
  expect(field.firstElementChild?.textContent).toBe("z3  ");
  expect(screen.queryByText("Unsaved edits")).toBeNull();
});
