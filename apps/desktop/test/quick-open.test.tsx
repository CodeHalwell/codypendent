import { fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { QuickOpen } from "../src/components/workbench/QuickOpen.js";
import { quickMatches } from "../src/components/workbench/quickMatch.js";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
const files = ["lib/main.ts", "src/helper.ts", "lib/TestExplorer.tsx", "src/module/map.ts"];
const props = {
  repository: "/dev", path: "lib/main.ts", recent: ["src/helper.ts"],
  outline: [{ name: "getManifest", line: 42, character: 7 }, { name: "fetch", line: 2 }],
  onOpen: vi.fn(), onClose: vi.fn(), onCommands: vi.fn(),
};
beforeEach(() => {
  window.__CODY_WORKBENCH_PAGE__ = "test";
  vi.clearAllMocks();
  invoke.mockResolvedValue({ paths: files, limited: false, skipped: 0 });
});
afterEach(() => { delete window.__CODY_WORKBENCH_PAGE__; });

it("ranks names over path substrings and recognises path separators, positions and fuzzy words", () => {
  const search = (term: string) => quickMatches(term, files, props.path, props.outline);
  expect(search("ltexp")[0].path).toBe("lib/TestExplorer.tsx");
  expect(search("./src\\modMAP:15:8")[0]).toEqual({ path: "src/module/map.ts", line: 14, character: 7 });
  expect(search(".\\src\\helper.ts:3:9")[0]).toEqual({ path: "src/helper.ts", line: 2, character: 8 });
  expect(search(":24")[0]).toEqual({ path: "lib/main.ts", line: 23, character: 0 });
  expect(search("map")[0].path).toBe("src/module/map.ts");
  expect(search("no match")).toEqual([]);
  expect(search("@getMan")[0].character).toBe(7);
  expect(quickMatches("@", [], null, [])).toEqual([]);
});

it("shows recent files only once and allows keyboard jumps without refetching", async () => {
  render(<QuickOpen {...props}/>);
  const input = screen.getByRole("combobox");
  expect(document.activeElement).toBe(input);
  await screen.findByText("main.ts");
  expect(screen.getAllByRole("option")).toHaveLength(4);
  expect(screen.getAllByRole("option")[0].textContent).toContain("helper.ts");
  fireEvent.keyDown(input, { key: "ArrowDown" });
  expect(screen.getByRole("option", { selected: true }).textContent).toContain("main.ts");
  fireEvent.change(input, { target: { value: "none" } });
  fireEvent.keyDown(input, { key: "Enter" });
  expect(props.onOpen).not.toHaveBeenCalled();
  fireEvent.change(input, { target: { value: "texp:17:3" } });
  fireEvent.keyDown(input, { key: "Enter", isComposing: true });
  expect(props.onOpen).not.toHaveBeenCalled();
  fireEvent.keyDown(input, { key: "Enter" });
  expect(props.onOpen).toHaveBeenCalledWith({ path: "lib/TestExplorer.tsx", line: 16, character: 2 });
  expect(props.onClose).toHaveBeenCalledTimes(1);
  expect(invoke).toHaveBeenCalledTimes(1);
  expect(invoke).toHaveBeenCalledWith("workspace_file_index", { repository: "/dev", pageKey: "test" });
});

it("jumps to an outline entry without opening the index and routes > to commands", () => {
  render(<QuickOpen {...props} initialQuery="@"/>);
  fireEvent.click(screen.getByText("fetch"));
  expect(props.onOpen).toHaveBeenCalledWith({ path: "lib/main.ts", name: "fetch", line: 2, character: 0 });
  fireEvent.change(screen.getByRole("combobox"), { target: { value: ">" } });
  expect(props.onCommands).toHaveBeenCalledOnce();
  expect(invoke).not.toHaveBeenCalled();
});

it("distinguishes unavailable files from empty matches and dismisses with Escape", async () => {
  invoke.mockRejectedValueOnce(new Error("Checkout changed"));
  render(<QuickOpen {...props} recent={[]}/>);
  expect((await screen.findByRole("alert")).textContent).toContain("Checkout changed");
  expect(screen.queryByText("No matching files")).toBeNull();
  fireEvent.keyDown(screen.getByRole("combobox"), { key: "Escape" });
  expect(props.onClose).toHaveBeenCalledOnce();
});
