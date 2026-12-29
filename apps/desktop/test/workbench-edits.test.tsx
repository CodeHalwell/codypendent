import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Files } from "../src/components/workbench/Files.js";
import { Changes } from "../src/components/workbench/Changes.js";
import { canCloseWorkbench } from "../src/components/workbench/editorGuard.js";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (command: string, args: unknown) => command === "workspace_folders" ? Promise.resolve([]) : invoke(command, args),
}));

beforeEach(() => {
  window.__CODY_WORKBENCH_PAGE__ = "page";
  invoke.mockReset().mockResolvedValue(undefined);
});
afterEach(() => {
  vi.restoreAllMocks();
  delete window.__CODY_WORKBENCH_PAGE__;
});

const button = (name: string | RegExp) => screen.getByRole("button", { name });
const click = (name: string | RegExp) => fireEvent.click(button(name));
const mutations = () => invoke.mock.calls.filter(([command]) => command === "workspace_git_action");

async function editFile() {
  invoke.mockResolvedValueOnce({ entries: [{ name: "file.ts", directory: false }] })
    .mockResolvedValueOnce({ text: "old\r\n", truncated: false });
  render(<Files repository="/repo" active />);
  fireEvent.click(await screen.findByRole("button", { name: "file.ts" }));
  fireEvent.click(await screen.findByRole("button", { name: "Edit file" }));
  const input = screen.getByRole("textbox", { name: "Edit file.ts" });
  fireEvent.change(input, { target: { value: "new\n" } });
  return input;
}

it("saves against the exact previous bytes and preserves CRLF", async () => {
  const input = await editFile();
  invoke.mockResolvedValueOnce(undefined);
  fireEvent.keyDown(input, { key: "s", metaKey: true });
  await screen.findByText("Saved");
  expect(invoke).toHaveBeenCalledWith("workspace_save_file", {
    pageKey: "page", repository: "/repo", path: "file.ts", expected: "old\r\n", text: "new\r\n",
  });
  expect(screen.getByText("new")).toBeTruthy();
  expect(canCloseWorkbench()).toBe(true);
});

it("keeps edits on native conflict and guards unsaved navigation until explicit discard", async () => {
  const input = await editFile();
  invoke.mockRejectedValueOnce("This file changed on disk.");
  click("Save");
  expect((await screen.findByRole("alert")).textContent).toContain("changed on disk");
  expect(invoke).toHaveBeenCalledWith("workspace_editor_dirty", { pageKey: "page", dirty: true });
  click("Back to files");
  expect((input as HTMLTextAreaElement).value).toBe("new\n");
  click("Keep editing");
  expect(screen.getByRole("textbox")).toBe(input);
  click("Cancel");
  click("Discard");
  expect(screen.getByText("old")).toBeTruthy();
  expect(canCloseWorkbench()).toBe(true);
});

const diff = "--- a/f\n+++ b/f\n@@ -1,3 +1,2 @@\n-old\n-another\n+new\n end\n";

async function openChange(staged = false) {
  invoke.mockResolvedValueOnce([{ path: "f", staged, status: "M" }])
    .mockResolvedValueOnce(diff).mockImplementation(async command => command === "workspace_changes" ? [] : undefined);
  render(<Changes repository="/repo" active />);
  fireEvent.click(await screen.findByText("f"));
  await screen.findByText("new");
}

it("aligns replacements, unmatched deletions and context in split mode", async () => {
  await openChange();
  click("Split diff");
  expect(screen.getByText("old").closest(".wb-sides")).toBe(screen.getByText("new").closest(".wb-sides"));
  expect(screen.getByText("another").closest(".wb-sides")?.querySelector(".blank")).toBeTruthy();
  expect(screen.getAllByText("end")).toHaveLength(2);
  click("Split diff");
  expect(screen.getAllByText("end")).toHaveLength(1);
});

it.each([false, true])("mutates only the reviewed file and refreshes Git, staged=%s", async staged => {
  await openChange(staged);
  click(staged ? "Unstage" : "Stage");
  await screen.findByText("Working tree clean");
  expect(mutations()).toEqual([["workspace_git_action", {
    pageKey: "page", repository: "/repo",
    request: { path: "f", action: staged ? "unstage" : "stage", status: "M", expected: diff, confirmed: false },
  }]]);
});

it("requires an explicit confirmation for revert and supports cancellation", async () => {
  await openChange();
  click(/Revert/);
  click("Cancel");
  expect(mutations()).toHaveLength(0);
  click(/Revert/);
  expect(screen.getByRole("group", { name: "Confirm revert" }).textContent).toContain("cannot be undone");
  click("Confirm revert");
  await waitFor(() => expect(mutations()).toHaveLength(1));
  expect(mutations()[0][1].request).toEqual({ path: "f", status: "M", action: "revert", expected: diff, confirmed: true });
});

it("allows staging new files without offering destructive removal", async () => {
  invoke.mockResolvedValueOnce([{ path: "new", staged: false, status: "?" }])
    .mockResolvedValueOnce({ text: "new content", truncated: false });
  render(<Changes repository="/repo" active />);
  fireEvent.click(await screen.findByText("new"));
  await screen.findByText("new content");
  expect(button("Stage")).toBeTruthy();
  expect(screen.queryByRole("button", { name: /Revert/ })).toBeNull();
});
