import { FileSessions } from "../src/components/workbench/FileSessions.js";
import { fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Files } from "../src/components/workbench/Files.js";
import { canCloseWorkbench } from "../src/components/workbench/editorGuard.js";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
const ide = { explorer: true, onToggleExplorer: vi.fn(), onAsk: vi.fn(), onLocation: vi.fn() };
const sample = "const field = 'text'\r\nexport function Profile() {\r\n  return <img src='abc' />\r\n}";
beforeEach(() => {
  window.__CODY_WORKBENCH_PAGE__ = "page";
  vi.clearAllMocks();
  invoke.mockImplementation(async (command, { path }) => {
    if (command === "workspace_changes") return [{ path: "profile.tsx", status: "M" }];
    if (command === "workspace_list_files") {
      return { entries: ["profile.tsx", "large.ts", "index.html"].map(name => ({ name, directory: false })) };
    }
    if (command === "workspace_read_file") {
      return { text: path === "profile.tsx" ? sample : "other", truncated: path === "large.ts" };
    }
  });
});
afterEach(() => { delete window.__CODY_WORKBENCH_PAGE__; });

const show = async () => {
  const view = render(<Files repository="/repo" ide={ide} active />);
  fireEvent.click(await screen.findByRole("button", { name: "profile.tsx" }));
  await screen.findByLabelText("Read-only preview of profile.tsx");
  return view;
};
function click(name: string) {
  fireEvent.click(screen.getByRole("button", { name }));
}

it("keeps tabs, outline and recent files local to this repository", async () => {
  const view = await show();
  expect(view.container.querySelector(".ide-keyword")?.textContent).toBe("const");
  expect(view.container.querySelector("img")).toBeNull();
  expect(screen.getByText("M")).toBeTruthy();
  fireEvent.click(screen.getByText("Outline"));
  fireEvent.click(screen.getByText("Profile", { selector: "bdi" }));
  const text = screen.getByLabelText<HTMLTextAreaElement>("Read-only preview of profile.tsx");
  expect(text.selectionStart).toBe(text.value.indexOf("export"));
  expect(ide.onLocation).toHaveBeenLastCalledWith(expect.stringContaining("Ln 2, Col 1"));
  click("index.html");
  await screen.findByLabelText("Read-only preview of index.html");
  expect(screen.getByRole("button", { name: "Open profile.tsx" })).toBeTruthy();
  click("Close index.html");
  await screen.findByLabelText("Read-only preview of profile.tsx");
  click("Close profile.tsx");
  expect(screen.queryByRole("textbox")).toBeNull();
  fireEvent.click(screen.getByText("Timeline"));
  expect(screen.getAllByText("index.html").length).toBeGreaterThan(1);
  view.rerender(<Files repository="/another" ide={ide} active />);
  await screen.findByRole("button", { name: "index.html" });
  expect(within(screen.getByRole("group", { name: "Open files" })).queryAllByRole("button")).toEqual([]);
  expect(screen.getAllByText("index.html")).toHaveLength(1);
});

it("isolates split tabs by repository and forgets closed files", async () => {
  const files = (repository: string) => <FileSessions><Files repository={repository} ide={ide} active /></FileSessions>;
  const view = render(files("/repo"));
  fireEvent.click(await screen.findByRole("button", { name: "profile.tsx" }));
  click("index.html");
  await screen.findByLabelText("Read-only preview of index.html");
  click("Split editor");
  fireEvent.change(screen.getByLabelText("Split file"), { target: { value: "profile.tsx" } });
  view.rerender(files("/another"));
  await screen.findByRole("button", { name: "index.html" });
  expect(screen.queryByLabelText("Open profile.tsx")).toBeNull();
  expect(screen.queryByLabelText("Split file")).toBeNull();
  view.rerender(files("/repo"));
  expect(screen.getByLabelText<HTMLSelectElement>("Split file").value).toBe("profile.tsx");
  expect(screen.getByLabelText("Open index.html").getAttribute("aria-current")).toBe("true");
  click("Close profile.tsx");
  click("Close index.html");
  view.rerender(files("/another"));
  view.rerender(files("/repo"));
  expect(within(screen.getByLabelText("Open files")).queryAllByRole("button")).toEqual([]);
  localStorage.removeItem("codypendent.editor");
});

it("adds just the selected range to the draft on explicit request", async () => {
  await show();
  const text = screen.getByLabelText<HTMLTextAreaElement>("Read-only preview of profile.tsx");
  text.setSelectionRange(text.value.indexOf("export"), text.value.indexOf("}"));
  fireEvent.select(text);
  expect(ide.onAsk).not.toHaveBeenCalled();
  expect(ide.onLocation).toHaveBeenLastCalledWith(expect.stringContaining("Ln 4, Col 1"));
  click("Ask agent");
  expect(ide.onAsk).toHaveBeenCalledWith("profile.tsx:2–3\n> export function Profile() {\n>   return <img src='abc' />\n> ");
});

it("keeps edits through tab switches, guards tab closes and saves against the original bytes", async () => {
  await show();
  click("Edit file");
  const editor = screen.getByLabelText<HTMLTextAreaElement>("Edit profile.tsx");
  fireEvent.change(editor, { target: { value: "first\nsecond" } });
  click("index.html");
  await screen.findByLabelText("Read-only preview of index.html");
  expect(screen.queryByText("Discard unsaved edits?")).toBeNull();
  click("Close profile.tsx");
  const resumed = await screen.findByLabelText<HTMLTextAreaElement>("Edit profile.tsx");
  expect(resumed.value).toBe("first\nsecond");
  expect(screen.getByText("Discard unsaved edits?")).toBeTruthy();
  click("Keep editing");
  fireEvent.keyDown(resumed, { key: "r", metaKey: true });
  expect(screen.getByText("Discard unsaved edits?")).toBeTruthy();
  click("Keep editing");
  fireEvent.keyDown(resumed, { key: "s", metaKey: true });
  await screen.findByText("Saved");
  expect(invoke).toHaveBeenCalledWith("workspace_save_file", {
    pageKey: "page", repository: "/repo", path: "profile.tsx", expected: sample, text: "first\r\nsecond",
  });
  expect(canCloseWorkbench()).toBe(true);
  click("large.ts");
  await screen.findByText(/512 KB/);
  expect(screen.queryByRole("button", { name: "Edit file" })).toBeNull();
});
