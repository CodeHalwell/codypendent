import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { filesChanged } from "../src/components/workbench/reviewIO.js";
import { AgentCheckpoint } from "../src/components/workbench/AgentCheckpoint.js";
import { TestExplorer } from "../src/components/workbench/TestExplorer.js";
import { Agents } from "../src/components/workbench/Agents.js";
import { MergeManager } from "../src/components/workbench/MergeManager.js";
import { clearTests, recordTest, type Target } from "../src/components/workbench/testEvidence.js";
import type { Agent } from "../src/components/workbench/agentBatch.js";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke, Channel: class {} }));
const repository = "/fixture";
const props = { repository, active: true };
const target: Target = { kind: "test", runner: "unittest", path: "tests/test_math.py", name: "Math.test_sum", coverage: true };
const patch = "--- a/f\n+++ b/f\n@@ -1 +1 @@\n-one\n+two\n@@ -12 +12 @@\n-old\n+new\n";
const agents = [{ id: "one", phase: "completed", patch: { artifact: { id: "abc" } } }] as Agent[];
const review = {
  base: "all", version: "all", patch, conflicts: [], applied: false, report: null,
  files: [{ path: "f", hunks: ["@@ -1 +1 @@", "@@ -12 +12 @@"] }, { path: "g", hunks: [] }],
};
const button = (name: string) => screen.findByRole("button", { name });
const click = async (name: string) => fireEvent.click(await button(name));
const calls = (name: string) => invoke.mock.calls.filter(([cmd]) => cmd === name).map(([, args]) => args);

beforeEach(() => {
  window.__CODY_WORKBENCH_PAGE__ = "fixture";
  localStorage.clear();
  invoke.mockReset().mockImplementation(async command => {
    if (command === "discover_tests") return { files: [], debug: [], truncated: false, skipped: 0 };
    if (command === "list_models") return { models: [{ id: "test" }] };
    if (command === "agents_list" || command === "agents_start") return [];
  });
});
afterEach(() => { delete window.__CODY_WORKBENCH_PAGE__; clearTests(repository); localStorage.clear(); });

it("retains exact failures per checkout and reruns them only on approval without persisting logs", async () => {
  recordTest(repository, target, false);
  const other = render(<TestExplorer active repository="/other" />);
  await screen.findByText(/0 test files/);
  expect(screen.queryByText("Rerun exact test")).toBeNull();
  other.unmount();
  render(<TestExplorer {...props}/>);
  await click("Rerun exact test");
  expect(calls("dev_start")).toHaveLength(0);
  await click("Run test");
  const [{ request, events }] = calls("dev_start");
  expect(request).toEqual(target);
  act(() => {
    events.onmessage({ kind: "output", text: "do not store this" });
    events.onmessage({ kind: "exit", ok: true, code: 0 });
  });
  await screen.findByText("Failed →");
  expect(screen.getByText("Passed")).toBeTruthy();
  expect(JSON.stringify(localStorage)).not.toContain("do not store this");
  await click("Clear history");
  expect(screen.queryByText("Rerun exact test")).toBeNull();
});

it("hands a failure to one isolated Build agent without starting it before approval", async () => {
  recordTest(repository, target, false);
  const open = vi.fn();
  const tests = render(<TestExplorer {...props} onAgents={open}/>);
  await click("Prepare isolated fix");
  expect(open).toHaveBeenCalledOnce();
  tests.unmount();
  render(<Agents {...props}/>);
  const start = await button("Run 1 agent");
  await waitFor(() => expect(start.hasAttribute("disabled")).toBe(false));
  expect(calls("agents_start")).toHaveLength(0);
  fireEvent.click(start);
  await waitFor(() => expect(calls("agents_start")[0].tasks).toEqual([
    { model: "test", objective: expect.stringContaining("Math.test_sum") },
  ]));
});

it("retests a single agent using the failed case and invalidates the proof on hunk selection", async () => {
  recordTest(repository, target, false);
  invoke.mockResolvedValueOnce(review)
    .mockResolvedValueOnce({ ...review, report: { passed: true, output: "ok" } })
    .mockResolvedValueOnce({ ...review, version: "partial" });
  render(<MergeManager repository={repository} agents={agents}/>);
  await click("Merge manager");
  await click("Preview patch");
  await click("Run tests");
  await button("Apply tested patch…");
  expect(calls("workspace_merge")[1].request).toMatchObject({ suite: { test: target }, expected: "all", action: "test" });
  fireEvent.click(screen.getByText("Select files and hunks"));
  fireEvent.click(screen.getByLabelText("Include hunk 1 in f"));
  await waitFor(() => expect(calls("workspace_merge")[2].request).toMatchObject({
    selection: { base: "all", skip: { 0: [0] } }, action: "preview",
  }));
  expect(screen.queryByText("Apply tested patch…")).toBeNull();
});

it("clears the applied notice after undo on the same checkout", async () => {
  const tested = { ...review, report: { passed: true, output: "ok" } };
  invoke.mockResolvedValueOnce(review).mockResolvedValueOnce(tested)
    .mockResolvedValueOnce({ ...tested, applied: true })
    .mockResolvedValueOnce(review).mockResolvedValueOnce({ ...review, applied: true });
  render(<><AgentCheckpoint repository={repository}/><MergeManager repository={repository} agents={agents}/></>);
  for (const name of ["Merge manager", "Preview patch", "Run tests", "Apply tested patch…", "Confirm apply"]) await click(name);
  await screen.findByText(/Applied as unstaged/);
  act(() => filesChanged("/other"));
  expect(screen.getByText(/Applied as unstaged/)).toBeTruthy();
  await click("Review last applied patch");
  await click("Confirm undo");
  await screen.findByText(/Agent patch undone/);
  expect(screen.queryByText(/Applied as unstaged/)).toBeNull();
  expect(screen.queryByText("Apply tested patch…")).toBeNull();
});

it("requires confirmation for a reviewed checkpoint and surfaces a stale undo", async () => {
  invoke.mockResolvedValueOnce(review).mockRejectedValueOnce("Changed after apply");
  render(<AgentCheckpoint repository={repository}/>);
  expect(invoke).not.toHaveBeenCalled();
  await click("Review last applied patch");
  await button("Confirm undo");
  expect(calls("workspace_merge")).toHaveLength(1);
  await click("Confirm undo");
  expect((await screen.findByRole("alert")).textContent).toMatch(/Changed after apply/);
  expect(calls("workspace_merge")[1].request).toMatchObject({ action: "undo", sources: [], expected: "all", confirmed: true });
  expect(screen.queryByText("Confirm undo")).toBeNull();
});

const entry = {
  id: "current", at: 1700000000, head: "abcdef0123", version: "v1", status: "applied",
  files: { f: "ready", g: "ready", h: "edited", i: "staged" }, selective: true,
};

it("previews only selected eligible files and confirms the exact reviewed selection", async () => {
  invoke.mockResolvedValueOnce({ history: [entry, { ...entry, id: "previous", status: "archived", files: { z: "inactive" } }] })
    .mockResolvedValueOnce({ patch, version: "partial", applied: false })
    .mockResolvedValueOnce({ patch, version: "partial", applied: true })
    .mockResolvedValueOnce({ history: [{ ...entry, files: { ...entry.files, f: "undone" } }] });
  render(<AgentCheckpoint repository={repository}/>);
  await click("Checkpoint history");
  await screen.findByText("Edited since apply");
  expect(screen.getByRole("option", { name: /Archived · 1 file ·/ })).toBeTruthy();
  expect(screen.getByRole("option", { name: /Applied · 4 files ·/ })).toBeTruthy();
  expect(screen.getByLabelText<HTMLInputElement>("Undo h").disabled).toBe(true);
  expect(screen.getByLabelText<HTMLInputElement>("Undo i").disabled).toBe(true);
  fireEvent.change(screen.getByLabelText("Applied checkpoints"), { target: { value: "previous" } });
  expect(screen.queryByText("Preview selected undo")).toBeNull();
  expect(screen.getByText(/record is read-only/)).toBeTruthy();
  fireEvent.change(screen.getByLabelText("Applied checkpoints"), { target: { value: "current" } });
  fireEvent.click(screen.getByLabelText("Undo g"));
  await click("Preview selected undo");
  await button("Confirm selected undo");
  expect(calls("workspace_merge").map(row => row.request)).toEqual([
    { action: "history", sources: [] },
    { action: "inspect", id: entry.id, paths: ["f"], sources: [] },
  ]);
  await click("Confirm selected undo");
  await screen.findByText("Undid agent changes in 1 file.");
  await screen.findByText("Undone");
  expect(calls("workspace_merge")[2].request).toEqual({
    action: "rollback", confirmed: true, id: entry.id, expected: "partial", paths: ["f"], sources: [],
  });
});

it("invalidates the rollback preview on selection changes and refuses a stale confirmation", async () => {
  invoke.mockResolvedValueOnce({ history: [entry] })
    .mockResolvedValueOnce({ patch, version: "all", applied: false })
    .mockResolvedValueOnce({ patch, version: "one", applied: false })
    .mockRejectedValueOnce(Error("Changed since review"));
  render(<AgentCheckpoint repository={repository}/>);
  await click("Checkpoint history");
  await click("Preview selected undo");
  await button("Confirm selected undo");
  fireEvent.click(screen.getByLabelText("Undo g"));
  expect(screen.queryByText("Confirm selected undo")).toBeNull();
  await click("Preview selected undo");
  await click("Confirm selected undo");
  await screen.findByText(/Changed since review/);
  expect(screen.queryByText("Confirm selected undo")).toBeNull();
});

it("compares a baseline then prepares a private repair and retests only on approval", async () => {
  const agent = (id: string) => ({
    id, phase: "completed", task: { model: "agent", objective: "Fix math" },
    patch: { preview: patch, preview_truncated: false, files: ["f"], additions: 2, deletions: 2, artifact: { id: "patch-" + id } },
    questions: [], approvals: [], tools: 1, session: null, run: null, reply: "", error: null, activity: "Done",
  });
  let current = agent("initial");
  invoke.mockImplementation(async (command, args) => {
    if (command === "agents_list") return [current];
    if (command === "agents_start") { current = agent("fixed"); return [current]; }
    if (command === "list_models") return { models: [{ id: "agent" }] };
    if (command !== "workspace_merge") throw Error("unexpected command");
    const { action } = args.request;
    if (action === "compare") return { ...review, baseline: { passed: true, output: "clean suite" },
      report: { passed: false, output: "private traceback" } };
    if (action === "test") return { ...review, version: "repair", report: { passed: true, output: "now passes" } };
    return { ...review, version: current.id === "initial" ? "all" : "repair" };
  });
  render(<Agents {...props}/>);
  await click("Merge manager");
  await click("Preview patch");
  await button("Run tests");
  fireEvent.change(screen.getByLabelText("Test command"), { target: { value: JSON.stringify("python") } });
  await click("Test HEAD and patch");
  await screen.findByText("HEAD · Passed");
  expect(screen.queryByText("Apply tested patch…")).toBeNull();
  expect(calls("workspace_merge")[1].request).toMatchObject({ action: "compare", expected: "all", suite: "python" });
  await click("Prepare repair draft");
  const task = await screen.findByRole<HTMLTextAreaElement>("textbox", { name: "Agent 1" });
  expect(task.value).toContain("python");
  expect(task.value).not.toContain("private traceback");
  expect(task.value).not.toContain("+two");
  expect(calls("agents_start")).toHaveLength(0);
  await waitFor(() => expect(screen.getByRole<HTMLButtonElement>("button", { name: "Run 1 agent" }).disabled).toBe(false));
  await click("Run 1 agent");
  await button("Retest repair");
  expect(calls("workspace_merge").map(row => row.request.action)).toEqual(["preview", "compare", "preview"]);
  await click("Retest repair");
  await button("Apply tested patch…");
  expect(calls("workspace_merge")[3].request).toMatchObject({
    action: "test", expected: "repair", suite: "python", sources: [{ id: "fixed", artifact: "patch-fixed" }],
  });
  expect(calls("agents_start")).toHaveLength(1);
  expect(JSON.stringify(localStorage)).not.toContain("private traceback");
});
