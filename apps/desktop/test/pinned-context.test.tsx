import { act, fireEvent, render, renderHook, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { PinnedContext, usePins } from "../src/components/workbench/PinnedContext.js";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
beforeEach(() => {
  window.__CODY_WORKBENCH_PAGE__ = "page";
  invoke.mockReset();
});
afterEach(() => { delete window.__CODY_WORKBENCH_PAGE__; });

it("replaces named snapshots, counts UTF-8 bytes and discards pins across chat and workspace changes", () => {
  const { result, rerender } = renderHook(({ repo, chat }) => usePins(repo, chat),
    { initialProps: { repo: "/app", chat: "one" } });
  const pin = (body: string) => act(() => result.current.pin({ label: "notes", body }));
  pin("draft");
  pin("revised");
  expect(result.current.pins).toEqual([{ label: "notes", body: "revised" }]);
  expect(() => pin("🦊".repeat(8200))).toThrow("32 KiB");
  expect(result.current.suffix).toContain("revised");
  rerender({ repo: "/app", chat: "two" });
  expect(result.current.suffix).toBe("");
  pin("other chat");
  rerender({ repo: "/other", chat: "two" });
  rerender({ repo: "/app", chat: "one" });
  expect(result.current.suffix).toBe("");
});

function Panel() {
  const board = usePins("/repo", "test");
  return <PinnedContext repository="/repo" transcript={[]} board={board} active usage={null}/>;
}

it("previews bounded folder extracts before including edited text, skipping sensitive and generated paths", async () => {
  invoke.mockImplementation(async (command, { path }) => {
    if (command === "workspace_read_file") return { text: "extract " + path, truncated: path === "big.md" };
    const files = path ? Array.from({ length: 10 }, (_, i) => i + ".ts")
      : ["credentials.py", ".env", "big.md", "pic.jpg", "node_modules", "src"];
    return { entries: files.map(name => ({ name, directory: ["node_modules", "src"].includes(name) })) };
  });
  render(<Panel/>);
  await screen.findByText("src");
  fireEvent.click(screen.getByText("Preview folder"));
  const preview = await screen.findByLabelText<HTMLTextAreaElement>("Context preview");
  expect(preview.value.match(/extract src/g)).toHaveLength(8);
  expect(preview.value).not.toContain("big.md");
  expect(invoke.mock.calls.map(c => c[1].path)).not.toEqual(expect.arrayContaining(["credentials.py"]));
  expect(invoke.mock.calls.map(c => c[1].path)).not.toContain("node_modules");
  expect(screen.queryByText("Clear pins")).toBeNull();
  fireEvent.change(preview, { target: { value: "edited extract" } });
  fireEvent.click(screen.getByText("Pin to chat"));
  expect(screen.getByText(/Pinned context \(reference/).textContent).toContain("edited extract");
  fireEvent.click(screen.getByText("Clear pins"));
  expect(screen.queryByText("Exact text sent with your message")).toBeNull();
});

it("keeps an unavailable source distinct from an empty directory", async () => {
  invoke.mockResolvedValueOnce({ entries: [{ name: "lib.ts", directory: false }] })
    .mockRejectedValueOnce(Error("Source unavailable"));
  render(<Panel/>);
  fireEvent.click(await screen.findByText("lib.ts"));
  expect((await screen.findByRole("alert")).textContent).toContain("Source unavailable");
  expect(screen.queryByText("Pin to chat")).toBeNull();
});
