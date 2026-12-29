import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Changes } from "../src/components/workbench/Changes.js";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

const origin = { key: "github.com/cody/fixture", cli: "gh" };
const row = { title: "Repair index", number: 13, author: "dev", sha: "a".repeat(40), source: "fix", target: "main" };
const props = { repository: "/fixture", active: true };
const click = async (name: string | RegExp) => fireEvent.click(await screen.findByRole("button", { name }));
const patch = "diff --git a/a.ts b/a.ts\n--- a/a.ts\n+++ b/a.ts\n@@ -1 +1 @@\n-no\n+yes\n";
const responses = (detail: unknown) => {
  invoke.mockImplementation(async (command, { request }) => {
    if (command === "workspace_changes") return [];
    if (command !== "git_reviews") throw Error("Unexpected command");
    if (request.action === "origin") return origin;
    if (request.action === "list") return { rows: [row] };
    if (request.action === "detail") return detail;
    throw Error("Unexpected action");
  });
};

beforeEach(() => { invoke.mockReset(); window.__CODY_WORKBENCH_PAGE__ = "page"; });
afterEach(() => { delete window.__CODY_WORKBENCH_PAGE__; });

it("only reads the local origin initially and opens approved reviews pinned to the listed head", async () => {
  responses({
    ci: { checks: [{ name: "build", status: "failure" }] },
    threads: { notes: [
      { thread: "1", path: "a.ts", line: 9, body: "One" }, { thread: "1", body: "Reply" },
      { thread: "2", path: "../outside", line: 5, body: "Two" },
    ] },
    patch: { text: patch },
  });
  const onOpenFile = vi.fn();
  render(<Changes {...props} onOpenFile={onOpenFile} />);
  await click("Reviews");
  await screen.findByText(origin.key);
  expect(invoke.mock.calls.filter(([command]) => command === "git_reviews")).toEqual([
    ["git_reviews", { pageKey: "page", repository: props.repository, request: { action: "origin" } }],
  ]);
  await click("Load reviews");
  await click(/#13 Repair index/);
  await screen.findByText("failure");
  expect(screen.getByText("yes")).toBeTruthy();
  expect(screen.getByText("Reply")).toBeTruthy();
  expect(invoke).toHaveBeenLastCalledWith("git_reviews", {
    pageKey: "page", repository: props.repository, request: { action: "detail", expected: origin.key, number: row.number, sha: row.sha },
  });
  await click("Next thread");
  expect(screen.getByText("Two")).toBeTruthy();
  expect(screen.queryByRole("button", { name: /outside/ })).toBeNull();
  await click("Previous thread");
  await click(/Open local file/);
  expect(onOpenFile).toHaveBeenCalledWith("a.ts", 9);
  await click("Back to list");
  expect(screen.queryByText("failure")).toBeNull();
});

it("distinguishes unavailable CI, an empty discussion, and an incomplete diff", async () => {
  responses({ ci: null, threads: { notes: [] }, patch: { text: "", limited: true } });
  render(<Changes {...props} />);
  await click("Reviews");
  await click("Load reviews");
  await click(/#13 Repair index/);
  await screen.findByText(/CI unavailable/);
  expect(screen.getByText(/No inline review/)).toBeTruthy();
  expect(screen.getByText(/Partial diff/)).toBeTruthy();
  expect(screen.queryByText(/No file changes/)).toBeNull();
});

it("clears stale origin details on repository change and hides actions in read-only windows", async () => {
  responses(null);
  const { rerender } = render(<Changes {...props} />);
  await click("Reviews");
  await screen.findByText(origin.key);
  await click("Load reviews");
  await screen.findByText(row.title);
  rerender(<Changes {...props} repository="/other" readOnly />);
  await waitFor(() => expect(screen.queryByText(row.title)).toBeNull());
  expect(screen.queryByRole("button", { name: "Reviews" })).toBeNull();
  expect(screen.queryByText(origin.key)).toBeNull();
});
