import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Files } from "../src/components/workbench/Files.js";
import { Changes } from "../src/components/workbench/Changes.js";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (command: string, args: unknown) => command === "workspace_folders" ? Promise.resolve([]) : invoke(command, args),
}));

beforeEach(() => {
  window.__CODY_WORKBENCH_PAGE__ = "page";
  invoke.mockReset();
});
afterEach(() => { delete window.__CODY_WORKBENCH_PAGE__; });

it("opens repository folders lazily and renders numbered text without interpreting markup", async () => {
  invoke.mockResolvedValueOnce({ entries: [{ name: "src", directory: true }] })
    .mockResolvedValueOnce({ entries: [{ name: "file.ts", directory: false }] })
    .mockResolvedValueOnce({ text: "first\n<img src=x>\n", truncated: true });
  const { rerender } = render(<Files repository="/repo" active={false} />);
  expect(invoke).not.toHaveBeenCalled();
  rerender(<Files repository="/repo" active />);
  fireEvent.click(await screen.findByRole("button", { name: "src" }));
  fireEvent.click(await screen.findByRole("button", { name: "file.ts" }));
  const preview = await screen.findByRole("region", { name: /Read-only preview/ });
  expect(within(preview).getByText("<img src=x>").closest(".wb-line")?.textContent).toBe("2<img src=x>");
  expect(within(preview).getByText(/512 KB/)).toBeTruthy();
  expect(invoke).toHaveBeenLastCalledWith("workspace_read_file", expect.objectContaining({
    repository: "/repo", path: "src/file.ts", pageKey: "page",
  }));
  fireEvent.click(screen.getByRole("button", { name: "Back to files" }));
  expect(screen.queryByText("<img src=x>")).toBeNull();
});

it("discards late results from a different repository and recovers on refresh", async () => {
  let resolve!: (data: unknown) => void;
  invoke.mockReturnValueOnce(new Promise((done) => { resolve = done; }))
    .mockRejectedValueOnce("Unavailable")
    .mockResolvedValueOnce({ entries: [] });
  const { rerender } = render(<Files repository="/old" active />);
  rerender(<Files repository="/new" active />);
  expect((await screen.findByRole("alert")).textContent).toBe("Unavailable");
  fireEvent.click(screen.getByRole("button", { name: "Refresh files" }));
  await screen.findByText("Empty folder");
  await act(async () => resolve({ entries: [{ name: "private", directory: false }] }));
  expect(screen.queryByText("private")).toBeNull();
});

it("opens staged and unstaged hunks separately and previews untracked files without mutating Git", async () => {
  const diff = "--- a/f\n+++ b/f\n@@ -3 +3 @@\n-old\n+";
  invoke.mockResolvedValueOnce([
    { path: "f", staged: true, status: "M" },
    { path: "f", staged: false, status: "M" },
    { path: "new.ts", staged: false, status: "?" },
  ]).mockResolvedValueOnce(diff + "index\n").mockResolvedValueOnce(diff + "working\n")
    .mockResolvedValueOnce({ text: "untracked text", truncated: false })
    .mockImplementation(async (command) => command === "workspace_changes" ? [] : "");
  render(<Changes repository="/repo" active />);
  await screen.findByText("2 files changed");
  for (const [group, line] of [["Staged", "index"], ["Unstaged", "working"], ["Untracked", "untracked text"]]) {
    const section = within(screen.getByRole("region", { name: group }));
    fireEvent.click(section.getByRole("button"));
    const addition = (await section.findByText(line)).closest(".wb-line");
    expect(addition?.classList.contains("addition")).toBe(true);
    if (group !== "Untracked") {
      expect(addition?.textContent).toBe("3+" + line);
      expect(invoke).toHaveBeenLastCalledWith("workspace_diff", expect.objectContaining({ path: "f", staged: group === "Staged" }));
    }
  }
  fireEvent.click(screen.getByRole("button", { name: "Refresh changes" }));
  await screen.findByText("Working tree clean");
});

it("waits for native authorisation before asking for files on a restored pane", async () => {
  delete window.__CODY_WORKBENCH_PAGE__;
  invoke.mockResolvedValueOnce({ entries: [{ name: "README.md", directory: false }] });
  render(<Files repository="/repo" active />);
  expect(invoke).not.toHaveBeenCalled();
  window.__CODY_WORKBENCH_PAGE__ = "new-page";
  act(() => { window.dispatchEvent(new Event("cody-workbench-ready")); });
  await screen.findByRole("button", { name: "README.md" });
  expect(invoke).toHaveBeenCalledWith("workspace_list_files", expect.objectContaining({ pageKey: "new-page" }));
});
