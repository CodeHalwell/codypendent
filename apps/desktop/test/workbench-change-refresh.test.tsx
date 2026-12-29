import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Changes } from "../src/components/workbench/Changes.js";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

const modified = { path: "src.ts", status: "M", staged: false };
const untracked = { path: "new.txt", status: "?", staged: false };
const advance = (ms: number) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });

beforeEach(() => {
  vi.useFakeTimers();
  invoke.mockReset();
  window.__CODY_WORKBENCH_PAGE__ = "page";
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.useRealTimers();
  delete window.__CODY_WORKBENCH_PAGE__;
});

it("shows external edits, refreshes open diffs even with unchanged status and preserves branch drafts", async () => {
  let version = 0;
  invoke.mockImplementation(async command => {
    if (command === "workspace_changes") return version ? [modified, untracked] : [];
    if (command === "workspace_diff") return "--- a/src.ts\n+++ b/src.ts\n@@ -1 +1 @@\n-old\n+edit" + version + "\n";
    if (command === "workspace_read_file") return { text: "preview" + version, truncated: false };
    if (command === "workspace_branches") return { current: "main", names: ["main"], version: "1", graph: "" };
    throw Error(command);
  });
  render(<Changes repository="/repo" active />);
  await advance(0);
  expect(screen.getByText("Working tree clean")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Branches" }));
  await advance(0);
  fireEvent.change(screen.getByLabelText("New branch name"), { target: { value: "draft" } });
  version++;
  await advance(2500);
  fireEvent.click(screen.getByRole("button", { name: /src.ts/ }));
  fireEvent.click(screen.getByRole("button", { name: /new.txt/ }));
  await advance(0);
  expect(screen.getByText("edit1")).toBeTruthy();
  expect(screen.getByText("preview1")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Revert…" }));
  expect(screen.getByRole("button", { name: "Confirm revert" })).toBeTruthy();
  version++;
  await advance(2500);
  expect(screen.getByText("edit2")).toBeTruthy();
  expect(screen.getByText("preview2")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Confirm revert" })).toBeNull();
  expect(screen.getByDisplayValue("draft")).toBeTruthy();
  version = 0;
  await advance(2500);
  expect(screen.getByText("Working tree clean")).toBeTruthy();
  invoke.mockClear();
  await advance(2500);
  expect(invoke.mock.calls.map(([command]) => command)).toEqual(["workspace_changes"]);
});

it("pauses hidden and inactive reads and coalesces focus events in a detached view", async () => {
  const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(true);
  invoke.mockResolvedValueOnce([]).mockResolvedValueOnce([modified]);
  const { rerender, unmount } = render(<Changes repository="/repo" active readOnly />);
  await advance(10000);
  expect(invoke).not.toHaveBeenCalled();
  hidden.mockReturnValue(false);
  document.dispatchEvent(new Event("visibilitychange"));
  window.dispatchEvent(new Event("pageshow"));
  window.dispatchEvent(new Event("focus"));
  await advance(100);
  expect(invoke).toHaveBeenCalledTimes(1);
  window.dispatchEvent(new Event("focus"));
  await advance(100);
  expect(screen.getByText("src.ts")).toBeTruthy();
  hidden.mockReturnValue(true);
  document.dispatchEvent(new Event("visibilitychange"));
  await advance(10000);
  hidden.mockReturnValue(false);
  rerender(<Changes repository="/repo" active={false} readOnly />);
  window.dispatchEvent(new Event("focus"));
  await advance(10000);
  expect(invoke).toHaveBeenCalledTimes(2);
  unmount();
  window.dispatchEvent(new Event("focus"));
  await advance(10000);
  expect(invoke).toHaveBeenCalledTimes(2);
});

it("waits for slow reads, discards pre-focus results, retries failures and ignores old repositories", async () => {
  let finish!: (data: unknown) => void;
  const slow = () => new Promise(resolve => { finish = resolve; });
  invoke.mockImplementationOnce(slow).mockRejectedValueOnce("Git busy").mockImplementationOnce(slow)
    .mockResolvedValueOnce([modified]);
  const { rerender } = render(<Changes repository="/old" active />);
  window.dispatchEvent(new Event("focus"));
  window.dispatchEvent(new Event("focus"));
  await advance(10000);
  expect(invoke).toHaveBeenCalledTimes(1);
  await act(async () => finish([untracked]));
  expect(screen.queryByText("new.txt")).toBeNull();
  await advance(100);
  expect(screen.getByRole("alert").textContent).toBe("Git busy");
  await advance(2500);
  expect(invoke).toHaveBeenCalledTimes(3);
  rerender(<Changes repository="/new" active />);
  await advance(0);
  await act(async () => finish([untracked]));
  expect(screen.getByText("src.ts")).toBeTruthy();
  expect(screen.queryByText("new.txt")).toBeNull();
});
