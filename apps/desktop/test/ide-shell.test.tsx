import { act, fireEvent, render, renderHook, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
// Load the full SVG catalogue during test collection, outside timed interactions.
import "../src/components/workbench/FileIcon.js";
import { useDesktopLayout } from "../src/components/workbench/useDesktopLayout.js";
import { App } from "../src/App.js";
import * as shellPool from "../src/components/workbench/shellPool.js";
import { viewCommandId } from "../src/components/CommandPalette.js";
import { NAV_GROUPS } from "../src/components/Navigation.js";
import type { DesktopTransport } from "../src/transport.js";
import { ContinuityTransport } from "./fixtures/ContinuityTransport.js";

vi.mock("@tauri-apps/api/core", async importOriginal => ({
  ...await importOriginal<typeof import("@tauri-apps/api/core")>(),
  invoke: async (command: string) => {
    switch (command) {
      case "workspace_file_index": return { paths: ["App.tsx", "index.ts", "src/utils/formatter.ts"], limited: false, skipped: 0 };
      case "workspace_list_files": return { entries: ["App.tsx", "index.ts"].map(name => ({ name, directory: false })), truncated: false };
      case "workspace_read_file": return { text: "export const answer = 42;", truncated: false };
      case "workspace_folders":
      case "workspace_changes":
      case "agents_list": return [];
      case "list_models": return { models: [{ id: "fixture" }], pinned: "fixture" };
      default: throw Error("Unexpected desktop request: " + command);
    }
  },
}));

// Keep the real shell lifecycle, but never create a PTY in a component test.
vi.mock("../src/components/workbench/Terminal.js", () => ({
  Terminal: ({ program, active }: { program?: string; active: boolean }) =>
    <div hidden={!active}>{program === "tui" ? "Fixture TUI" : "Fixture shell"}</div>,
}));

class Project extends ContinuityTransport {
  async currentRepository() { return { path: "/fixture/Stereo", name: "Stereo" }; }
}

beforeEach(() => {
  localStorage.clear();
  window.__CODY_WORKBENCH_PAGE__ = "fixture";
});
afterEach(() => {
  delete window.__CODY_WORKBENCH_PAGE__;
  delete document.documentElement.dataset.theme;
});

async function open() {
  const transport = new Project() as unknown as DesktopTransport;
  const app = render(<App makeTransport={() => transport} />);
  await screen.findByLabelText("Repository: /fixture/Stereo");
  return app;
}

const change = (label: string, value: string) => fireEvent.change(screen.getByLabelText(label), { target: { value } });

it("restores the chosen appearance and desktop layout when reopening the project", async () => {
  const first = await open();
  await screen.findByLabelText("Toggle explorer");
  change("Appearance", "dark");
  expect(document.documentElement.dataset.theme).toBe("dark");
  change("Appearance", "app-icon");
  fireEvent.click(screen.getByRole("radio", { name: "Petrol" }));
  fireEvent.click(screen.getByRole("button", { name: "Done" }));
  expect(document.querySelector(".ide-brand img")?.getAttribute("src")).toBe("/icons/petrol.png");
  expect(screen.getByRole("option", { name: "Workbench" })).toBeTruthy();
  expect(screen.getByRole("option", { name: "Chat" })).toBeTruthy();
  expect(screen.getByLabelText("Open Chat in separate window")).toBeTruthy();
  change("Desktop layout", "classic");
  expect(screen.queryByLabelText("Toggle explorer")).toBeNull();
  expect(screen.getByLabelText("Open Chat in separate window")).toBeTruthy();
  expect(document.querySelector(".chat-surface .workspace-main")).toBeTruthy();
  first.unmount();

  const second = await open();
  expect(screen.getByLabelText<HTMLSelectElement>("Desktop layout").value).toBe("classic");
  expect(document.documentElement.dataset.theme).toBe("dark");
  expect(document.querySelector(".workspace-brand-mark")?.getAttribute("src")).toBe("/icons/petrol.png");
  change("Appearance", "light");
  change("Desktop layout", "workbench");
  await screen.findByLabelText("Toggle explorer");
  second.unmount();

  await open();
  await screen.findByLabelText("Toggle explorer");
  expect(document.documentElement.dataset.theme).toBe("light");
  expect(document.querySelector(".ide-brand img")?.getAttribute("src")).toBe("/icons/petrol.png");
  change("Appearance", "system");
  expect(document.documentElement.dataset.theme).toBeUndefined();
});

it("keeps every destination in the Workbench navigation drawer and command palette", async () => {
  await open();
  fireEvent.click(screen.getByLabelText("Show sidebar"));
  const drawer = within(screen.getByRole("dialog", { name: "Workspace sidebar" }));
  for (const { group, views } of NAV_GROUPS) {
    const toggle = drawer.getByLabelText(group + " group");
    if (toggle.getAttribute("aria-expanded") === "false") fireEvent.click(toggle);
    for (const [view, label] of views) {
      const name = view === "library" ? "Session Library" : label;
      expect(drawer.getByLabelText(name + " View")).toBeTruthy();
    }
  }
  fireEvent.click(drawer.getByLabelText("Inbox View"));
  expect(screen.queryByRole("dialog", { name: "Workspace sidebar" })).toBeNull();
  expect(screen.getByLabelText("View navigation").textContent).toContain("Inbox");
  fireEvent.keyDown(window, { key: "P", code: "KeyP", metaKey: true, shiftKey: true });
  const palette = screen.getByRole("dialog", { name: "Command palette" });
  const ids = within(palette).getAllByRole("option").map(row => row.dataset.commandId);
  for (const { views } of NAV_GROUPS) {
    for (const [view] of views) expect(ids).toContain(viewCommandId(view));
  }
  fireEvent.click(palette.querySelector('[data-command-id="view:sessions"]')!);
  expect(screen.getByLabelText("Objective")).toBeTruthy();
});

const quickInput = () => screen.findByRole<HTMLInputElement>("combobox", { name: "Quick Open" });

it("opens a fuzzy path and jumps to a symbol from the Workbench keyboard shortcuts", async () => {
  await open();
  const draft = screen.getByLabelText<HTMLTextAreaElement>("Objective");
  fireEvent.change(draft, { target: { value: "Keep this draft" } });
  fireEvent.keyDown(draft, { key: "p", code: "KeyP", metaKey: true });
  const input = await quickInput();
  fireEvent.change(input, { target: { value: "src/fmt:1:8" } });
  await screen.findByRole("option", { name: /formatter.ts/ });
  fireEvent.keyDown(input, { key: "Enter" });
  const editor = await screen.findByLabelText<HTMLTextAreaElement>("Read-only preview of src/utils/formatter.ts");
  expect(editor.selectionStart).toBe(7);
  expect(document.activeElement).toBe(editor);
  fireEvent.keyDown(editor, { key: "O", code: "KeyO", ctrlKey: true, shiftKey: true });
  const symbols = await quickInput();
  expect(symbols.value).toBe("@");
  fireEvent.click(await screen.findByRole("option", { name: /answer/ }));
  expect(editor.selectionStart).toBe(0);
  expect(document.activeElement).toBe(editor);
  expect(draft.value).toBe("Keep this draft");
});

it("routes slash outside text fields to commands and switches between commands and Quick Open", async () => {
  await open();
  const draft = screen.getByLabelText("Objective");
  fireEvent.keyDown(draft, { key: "/" });
  expect(screen.queryByRole("dialog")).toBeNull();
  fireEvent.keyDown(window, { key: "/" });
  const palette = screen.getByRole("dialog", { name: "Command palette" });
  fireEvent.click(palette.querySelector('[data-command-id="editor:open"]')!);
  const input = await quickInput();
  expect(screen.queryByRole("dialog", { name: "Command palette" })).toBeNull();
  fireEvent.keyDown(input, { key: "/" });
  expect(screen.queryByRole("dialog", { name: "Command palette" })).toBeNull();
  fireEvent.change(input, { target: { value: ">" } });
  const reopened = screen.getByRole("dialog", { name: "Command palette" });
  expect(screen.queryByRole("dialog", { name: "Quick Open" })).toBeNull();
  fireEvent.click(reopened.querySelector('[data-command-id="editor:symbols"]')!);
  const symbols = await quickInput();
  expect(symbols.value).toBe("@");
  expect(screen.getByText("Open a file to search its symbols")).toBeTruthy();
  fireEvent.keyDown(symbols, { key: "Escape" });
  expect(screen.queryByRole("dialog")).toBeNull();
});

it("keeps the dirty-file guard when switching via Quick Open", async () => {
  await open();
  fireEvent.click(await screen.findByRole("button", { name: "App.tsx" }));
  fireEvent.click(await screen.findByRole("button", { name: "Edit file" }));
  change("Edit App.tsx", "unsaved");
  fireEvent.keyDown(window, { key: "p", code: "KeyP", ctrlKey: true });
  await quickInput();
  fireEvent.click(await screen.findByRole("option", { name: /formatter.ts/ }));
  await screen.findByLabelText("Read-only preview of src/utils/formatter.ts");
  fireEvent.click(screen.getByLabelText("Close App.tsx"));
  fireEvent.click(await screen.findByText("Keep editing"));
  expect(screen.getByLabelText<HTMLTextAreaElement>("Edit App.tsx").value).toBe("unsaved");
  expect(screen.queryByRole("dialog", { name: "Quick Open" })).toBeNull();
  expect(screen.getByLabelText("Open src/utils/formatter.ts")).toBeTruthy();
});

it("keeps the editor, agent draft and one terminal alive while switching tools", async () => {
  await open();
  const rail = within(screen.getByRole("group", { name: "Workspace tools" }));
  const tool = (name: string) => fireEvent.click(rail.getByLabelText(name));
  fireEvent.click(await screen.findByRole("button", { name: "App.tsx" }));
  const editor = await screen.findByLabelText("Read-only preview of App.tsx");
  const prompt = screen.getByLabelText<HTMLTextAreaElement>("Objective");
  fireEvent.change(prompt, { target: { value: "Review this file" } });
  const openTerminal = () => fireEvent.keyDown(window, { ctrlKey: true, key: "`", code: "Backquote" });
  openTerminal();
  const shell = await screen.findByText("Fixture shell");
  expect(editor.closest("[hidden]")).toBeNull();
  expect(prompt.closest("[hidden]")).toBeNull();

  for (const [name, control] of [["Changes", "Split diff"], ["Browser", "Page address"],
    ["Agents", "Agent 1 model"], ["Mods", "Workspace mods"]]) {
    tool(name);
    const panel = screen.getByRole("complementary", { name: name + " panel" });
    await within(panel).findByLabelText(control);
    expect(screen.getByText("Fixture shell")).toBe(shell);
    expect(shell.closest("[hidden]")).toBeNull();
  }
  tool("Files");
  expect(screen.getByLabelText("Read-only preview of App.tsx")).toBe(editor);
  expect(screen.getByLabelText<HTMLTextAreaElement>("Objective").value).toBe("Review this file");
  fireEvent.click(screen.getByLabelText("Hide terminal"));
  expect(shell.closest("[hidden]")).not.toBeNull();
  openTerminal();
  expect(screen.getByText("Fixture shell")).toBe(shell);
  fireEvent.click(screen.getByLabelText("Close terminal and end shell"));
  expect(shell.isConnected).toBe(false);
});

it("switches layouts without ending hidden shells or closing them from an unrelated panel", async () => {
  await open();
  expect(screen.queryByText("Fixture shell")).toBeNull();
  fireEvent.click(screen.getByLabelText("Toggle terminal"));
  const shell = await screen.findByText("Fixture shell");
  const tabs = within(screen.getByRole("group", { name: "Console view" }));
  fireEvent.click(tabs.getByText("Output"));
  expect(screen.getByLabelText("Agent output")).toBeTruthy();
  fireEvent.click(tabs.getByText("Problems"));
  expect(screen.getByLabelText("Agent problems")).toBeTruthy();
  fireEvent.keyDown(window, { ctrlKey: true, key: "`", code: "Backquote" });
  expect(tabs.getByText("Terminal").getAttribute("aria-pressed")).toBe("true");
  fireEvent.click(screen.getByLabelText("Hide terminal"));
  const close = vi.spyOn(shellPool, "closeShells");
  try {
    change("Desktop layout", "classic");
    expect(shell.isConnected).toBe(false);
    expect(screen.getByLabelText<HTMLSelectElement>("Desktop layout").value).toBe("classic");
    const rail = within(screen.getByRole("group", { name: "Workspace tools" }));
    if (!screen.queryByLabelText("Close panel")) fireEvent.click(rail.getByLabelText("Files"));
    fireEvent.click(screen.getByLabelText("Close panel"));
    expect(close).not.toHaveBeenCalled();
    fireEvent.click(rail.getByLabelText("Terminal"));
    fireEvent.click(screen.getByLabelText("Close panel"));
    expect(close).toHaveBeenCalledWith("/fixture/Stereo");
  } finally { close.mockRestore(); }
});

it("reveals a new chat and the repository when a Chat tool is expanded", async () => {
  localStorage.setItem("codypendent.desktop.layout", "classic");
  await open();
  fireEvent.click(within(screen.getByRole("group", { name: "Workspace tools" })).getByLabelText("Files"));
  const stage = document.querySelector(".wb-stage")!;
  fireEvent.click(screen.getByLabelText("Expand panel"));
  expect(stage.getAttribute("data-zoom")).toBe("true");
  fireEvent.click(within(document.querySelector<HTMLElement>(".workspace-bar")!).getByLabelText("New chat"));
  expect(stage.getAttribute("data-zoom")).toBe("false");
  fireEvent.click(screen.getByLabelText("Expand panel"));
  fireEvent.click(screen.getByLabelText("Repository: /fixture/Stereo"));
  expect(stage.getAttribute("data-zoom")).toBe("false");
});

it("restores the tab order, selection and independent Chat preview through layout changes", async () => {
  await open();
  const pick = async (name: string) => fireEvent.click(await screen.findByRole("button", { name }));
  const tabs = () => within(screen.getByLabelText("Open files")).queryAllByRole("button", { name: /^Open / })
    .map(button => button.getAttribute("aria-label"));
  await pick("App.tsx");
  await pick("index.ts");
  await pick("Open App.tsx");
  change("Desktop layout", "classic");
  const files = () => fireEvent.click(within(screen.getByRole("group", { name: "Workspace tools" })).getByLabelText("Files"));
  files();
  await pick("index.ts");
  await screen.findByLabelText("Read-only preview of index.ts");
  change("Desktop layout", "workbench");
  await screen.findByLabelText("Read-only preview of App.tsx");
  expect(tabs()).toEqual(["Open App.tsx", "Open index.ts"]);
  expect(screen.getByLabelText("Open App.tsx").getAttribute("aria-current")).toBe("true");
  await pick("Close App.tsx");
  change("Desktop layout", "classic");
  files();
  await screen.findByLabelText("Read-only preview of index.ts");
  change("Desktop layout", "workbench");
  await screen.findByLabelText("Read-only preview of index.ts");
  expect(tabs()).toEqual(["Open index.ts"]);
});

it("restores a dirty editor when a layout switch would discard it", async () => {
  await open();
  fireEvent.click(await screen.findByRole("button", { name: "App.tsx" }));
  fireEvent.click(await screen.findByRole("button", { name: "Edit file" }));
  change("Edit App.tsx", "keep this edit");
  fireEvent.click(within(screen.getByRole("group", { name: "Workspace tools" })).getByLabelText("Browser"));
  change("Desktop layout", "classic");
  expect(screen.getByText("Discard unsaved edits?").closest("[hidden]")).toBeNull();
  fireEvent.click(screen.getByText("Keep editing"));
  expect(screen.getByLabelText<HTMLTextAreaElement>("Edit App.tsx").value).toBe("keep this edit");
  expect(screen.getByLabelText<HTMLSelectElement>("Desktop layout").value).toBe("workbench");
});

it("runs the TUI and shell separately and restores the same TUI after hiding it", async () => {
  await open();
  const key = (shiftKey: boolean) => fireEvent.keyDown(window, { ctrlKey: true, shiftKey, code: "Backquote" });
  expect(screen.queryByText("Fixture TUI")).toBeNull();
  key(true);
  const tui = await screen.findByText("Fixture TUI");
  expect(screen.queryByText("Fixture shell")).toBeNull();
  key(false);
  const shell = await screen.findByText("Fixture shell");
  expect(tui.closest("[hidden]")).toBeNull();
  expect(shell.closest("[hidden]")).toBeNull();
  fireEvent.click(screen.getByLabelText("Hide TUI"));
  expect(tui.closest("[hidden]")).toBeTruthy();
  fireEvent.click(screen.getByLabelText("Open Codypendent TUI"));
  expect(screen.getByText("Fixture TUI")).toBe(tui);
  fireEvent.click(screen.getByLabelText("Expand panel"));
  expect(screen.getByLabelText("Objective").closest("[hidden]")).toBeTruthy();
  fireEvent.click(screen.getByLabelText("End TUI"));
  expect(tui.isConnected).toBe(false);
  expect(screen.getByText("Fixture shell")).toBe(shell);
  expect(screen.getByLabelText("Objective").closest("[hidden]")).toBeNull();
});

it("offers the TUI via the palette and keeps the Chat terminal alive when switching tools", async () => {
  await open();
  fireEvent.keyDown(window, { key: "k", metaKey: true });
  fireEvent.click(document.querySelector('[data-command-id="pane:tui"]')!);
  const first = await screen.findByText("Fixture TUI");
  change("Desktop layout", "classic");
  fireEvent.click(screen.getByText("Keep current layout"));
  expect(first.isConnected).toBe(true);
  change("Desktop layout", "classic");
  fireEvent.click(screen.getByText("Close TUI and switch"));
  expect(first.isConnected).toBe(false);
  const rail = within(screen.getByRole("group", { name: "Workspace tools" }));
  fireEvent.click(rail.getByLabelText("Codypendent TUI"));
  const second = await screen.findByText("Fixture TUI");
  fireEvent.click(rail.getByLabelText("Terminal"));
  const shell = await screen.findByText("Fixture shell");
  expect(second.closest("[hidden]")).toBeTruthy();
  fireEvent.click(rail.getByLabelText("Codypendent TUI"));
  expect(screen.getByText("Fixture TUI")).toBe(second);
  expect(shell.isConnected).toBe(true);
});

it("does not relaunch a TUI or shell when a different repository is selected", () => {
  const { result, rerender } = renderHook(path => useDesktopLayout(path), { initialProps: "/first" });
  act(() => {
    result.current.setPane("terminal");
    result.current.setPane("tui");
  });
  expect(result.current).toMatchObject({ pane: "tui", tui: true, terminal: "open" });
  rerender("/second");
  expect(result.current).toMatchObject({ pane: null, tui: false, terminal: "closed" });
  rerender("/first");
  expect(result.current).toMatchObject({ pane: null, tui: false, terminal: "closed" });
});

it("keeps Cmd+P as a palette fallback when no project is selected", async () => {
  const transport = Object.assign(new ContinuityTransport(), { currentRepository: async () => null });
  render(<App makeTransport={() => transport as unknown as DesktopTransport} />);
  await screen.findByLabelText("Toggle explorer");
  fireEvent.keyDown(window, { key: "p", code: "KeyP", metaKey: true });
  const palette = screen.getByRole("dialog", { name: "Command palette" });
  expect(palette.querySelector('[data-command-id="editor:open"]')).toBeNull();
  expect(screen.queryByRole("dialog", { name: "Quick Open" })).toBeNull();
});

it("opens repository settings before trying to start a TUI with no workspace", async () => {
  const transport = Object.assign(new ContinuityTransport(), { currentRepository: async () => null });
  render(<App makeTransport={() => transport as unknown as DesktopTransport} />);
  fireEvent.click(await screen.findByLabelText("Open Codypendent TUI"));
  expect((await screen.findByLabelText("View navigation")).textContent).toContain("Repository");
  expect(screen.queryByText("Fixture TUI")).toBeNull();
});
