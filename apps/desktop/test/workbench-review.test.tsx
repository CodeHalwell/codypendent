import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Changes } from "../src/components/workbench/Changes.js";
import { ProjectSearch } from "../src/components/workbench/ProjectSearch.js";
import { MergeManager } from "../src/components/workbench/MergeManager.js";
import type { Agent } from "../src/components/workbench/agentBatch.js";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

const props = { repository: "/fixture", active: true };
const auth = { repository: "/fixture", pageKey: "page" };
const patch = "--- a/f\n+++ b/f\n@@ -1 +1 @@\n-old\n+new\n@@ -12 +12 @@\n-old2\n+new2\n";
const edit = { path: "src/code.ts", expected: "a\nold\n", text: "a\nnew\n" };
const results = {
  count: 1, scanned: 6, skipped: 1, limited: false,
  files: [{ ...edit, hits: [{ line: 2, start: 2, end: 5, replacement: "new" }] }],
};
const click = (name: string) => fireEvent.click(screen.getByRole("button", { name }));
const change = (label: string, value: string) => fireEvent.change(screen.getByLabelText(label), { target: { value } });
const button = (name: string) => screen.findByRole("button", { name });

beforeEach(() => {
  invoke.mockReset();
  window.__CODY_WORKBENCH_PAGE__ = "page";
});
afterEach(() => { delete window.__CODY_WORKBENCH_PAGE__; });

function preview() {
  change("Find in files", "old");
  change("Include files", "*.ts");
  change("Exclude files", "**/tests/**");
  click("Regular expression");
  click("Show replacement");
  change("Replace with", "new");
  click("Preview");
}

it("opens the correct line and confirms the reviewed bytes before replacing or undoing", async () => {
  const open = vi.fn();
  invoke.mockResolvedValueOnce(results).mockResolvedValue(undefined);
  render(<ProjectSearch {...props} onOpenFile={open} />);
  preview();
  await button("Replace in 1 file…");
  expect(invoke).toHaveBeenCalledWith("workspace_search", { ...auth, query: {
    query: "old", replacement: "new", case_sensitive: false, regex: true, include: "*.ts", exclude: "**/tests/**",
  } });
  fireEvent.click(screen.getByTitle("Open src/code.ts at line 2"));
  expect(open).toHaveBeenCalledWith("src/code.ts", 2);
  click("Replace in 1 file…");
  expect(invoke).toHaveBeenCalledTimes(1);
  click("Confirm replacement");
  await button("Undo last replacement");
  expect(invoke).toHaveBeenLastCalledWith("workspace_save_batch", { ...auth, files: [edit] });
  click("Undo last replacement");
  await screen.findByText("Restored 1 file.");
  expect(invoke).toHaveBeenLastCalledWith("workspace_save_batch", { ...auth, files: [{ path: edit.path, expected: edit.text, text: edit.expected }] });
});

it("never offers replacement for a partial result or stale form", async () => {
  invoke.mockResolvedValueOnce({ ...results, limited: true }).mockResolvedValueOnce(results);
  render(<ProjectSearch {...props} />);
  preview();
  await screen.findByText(/Showing partial results/);
  expect(screen.queryByRole("button", { name: /Replace in/ })).toBeNull();
  click("Preview");
  await button("Replace in 1 file…");
  click("Replace in 1 file…");
  change("Replace with", "another");
  expect(screen.queryByRole("button", { name: "Confirm replacement" })).toBeNull();
  expect(invoke).toHaveBeenCalledTimes(2);
});

it("prepares a revision for a single hunk and sends only its index and complete reviewed diff to Git", async () => {
  const ask = vi.fn();
  invoke.mockResolvedValueOnce([{ path: "f", staged: false, status: "M" }])
    .mockResolvedValueOnce(patch).mockResolvedValue([]);
  render(<Changes {...props} onAsk={ask} />);
  fireEvent.click(await screen.findByText("f"));
  await button("Revise hunk 2");
  click("Revise hunk 2");
  expect(ask.mock.calls[0][0]).toContain("-old2\n+new2");
  expect(ask.mock.calls[0][0]).not.toContain("@@ -1 +1 @@");
  click("Discard hunk 1…");
  expect(invoke).toHaveBeenCalledTimes(2);
  click("Cancel");
  click("Stage hunk 2");
  await screen.findByText("Working tree clean");
  expect(invoke).toHaveBeenCalledWith("workspace_hunk", { ...auth, hunk: 1,
    request: { action: "stage", path: "f", expected: patch, status: "M", confirmed: false } });
});

it("loads branch history on demand and binds a branch switch to the reviewed version", async () => {
  const info = { names: ["main", "next"], version: "abc", current: "main", graph: "* abc change" };
  invoke.mockResolvedValueOnce([]).mockResolvedValueOnce(info).mockImplementation(async command =>
    command === "workspace_branches" ? { ...info, current: "next" } : []);
  render(<Changes {...props} />);
  await screen.findByText("Working tree clean");
  expect(invoke).toHaveBeenCalledTimes(1);
  click("Branches");
  await screen.findByLabelText("Commit graph");
  change("Local branch", "next");
  click("Switch");
  await screen.findByText("next", { selector: "strong" });
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("workspace_branches", {
    ...auth, edit: { name: "next", action: "switch", expected: "abc" },
  }));
});

const agents: Agent[] = ["one", "two"].map(id => ({
  id, phase: "completed", task: { model: "demo", objective: "Edit" }, session: null, run: null, activity: "", tools: 0,
  error: null, reply: "", approvals: [], questions: [],
  patch: { artifact: { id: id + "-patch", byte_length: 100 }, additions: 1, deletions: 1, preview: patch, preview_truncated: false, files: ["f"] },
}));

it("resolves an overlap, rejects failed tests and requires explicit confirmation on the same candidate", async () => {
  const candidate = { patch, version: "v1", conflicts: [], report: null, applied: false };
  invoke.mockResolvedValueOnce({ ...candidate, patch: "", conflicts: [{ step: 1, path: "f", text: "conflict" }] })
    .mockResolvedValueOnce(candidate)
    .mockResolvedValueOnce({ ...candidate, report: { passed: false, output: "error" } })
    .mockResolvedValueOnce({ ...candidate, report: { passed: true, output: "ok" } })
    .mockResolvedValueOnce({ ...candidate, applied: true });
  render(<MergeManager repository="/fixture" agents={agents} />);
  click("Merge manager");
  click("Preview merge");
  await button("Use edited file");
  change("Resolve f", "combined");
  click("Use edited file");
  await button("Run tests");
  expect(screen.queryByRole("button", { name: "Apply tested patch…" })).toBeNull();
  click("Run tests");
  await screen.findByText("Tests failed");
  expect(screen.queryByRole("button", { name: "Apply tested patch…" })).toBeNull();
  click("Run tests");
  await button("Apply tested patch…");
  click("Apply tested patch…");
  expect(invoke).toHaveBeenCalledTimes(4);
  click("Confirm apply");
  await screen.findByText(/Applied as unstaged/);
  expect(invoke).toHaveBeenLastCalledWith("workspace_merge", { ...auth, request: expect.objectContaining({
    action: "apply", expected: "v1", confirmed: true,
    sources: [{ id: "one", artifact: "one-patch" }, { id: "two", artifact: "two-patch" }],
    resolutions: [{ step: 1, path: "f", choice: "manual", text: "combined" }],
  }) });
});

it("keeps detached search and diff views read-only", async () => {
  invoke.mockResolvedValueOnce([{ path: "f", staged: false, status: "M" }]).mockResolvedValueOnce(patch);
  render(<><Changes {...props} readOnly /><ProjectSearch {...props} readOnly /></>);
  fireEvent.click(await screen.findByText("f"));
  await screen.findByText("new2");
  for (const name of [/Stage/, /Discard/, /Revert/, /Branches/, /Show replacement/]) {
    expect(screen.queryByRole("button", { name })).toBeNull();
  }
});
