import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Workbench } from "../src/components/workbench/Workbench.js";
import { defaults, parseMod, type Mod, type Pane } from "../src/components/workbench/preferences.js";

vi.mock("../src/components/workbench/Terminal.js", () => ({
  Terminal: () => <div>Shell instance</div>,
}));

const key = "codypendent.workbench.v1";
const saved = (): Mod => JSON.parse(localStorage.getItem(key)!);
const button = (name: string) => screen.getByRole<HTMLButtonElement>("button", { name });
const click = (name: string) => fireEvent.click(button(name));
const rail = () => within(screen.getByRole("group", { name: "Workspace tools" }))
  .getAllByRole("button").map(el => el.getAttribute("aria-label"));
const divider = () => screen.getByRole("separator", { name: "Resize panel" });
const showMods = () => screen.findByRole("region", { name: "Workspace mods" });

function Fixture() {
  const [pane, setPane] = useState<Pane | null>("mods");
  return <Workbench pane={pane} onChange={setPane} repository="/work/project"
    onInspect={vi.fn()} onPlugins={vi.fn()}><main>Chat</main></Workbench>;
}

let resizeStage: (width: number) => void;
beforeEach(() => {
  localStorage.clear();
  vi.stubGlobal("ResizeObserver", class {
    constructor(callback: (entries: { contentRect: { width: number } }[]) => void) {
      resizeStage = width => act(() => callback([{ contentRect: { width } }]));
    }
    observe() {}
    disconnect() {}
  });
});
afterEach(() => vi.unstubAllGlobals());

it("unpins, re-pins and moves tools, retaining their order after remount", async () => {
  const view = render(<Fixture />);
  await showMods();
  expect(button("Move files up").disabled).toBe(true);
  const toggle = () => fireEvent.click(screen.getByRole("checkbox", { name: "changes" }));
  toggle();
  expect(rail()).toEqual(["Files", "Terminal", "Codypendent TUI", "Browser", "Agents", "Mods"]);
  expect(button("Move changes up").disabled).toBe(true);
  toggle();
  expect(rail()).toEqual(["Files", "Terminal", "Codypendent TUI", "Browser", "Agents", "Changes", "Mods"]);
  click("Move changes up");
  expect(saved().pinned).toEqual(["files", "terminal", "tui", "browser", "changes", "agents"]);
  view.unmount();
  render(<Fixture />);
  expect(rail()).toEqual(["Files", "Terminal", "Codypendent TUI", "Browser", "Changes", "Agents", "Mods"]);
});

it("exports the live layout, applies a shared layout and resets to defaults", async () => {
  render(<Fixture />);
  await showMods();
  click("ocean");
  fireEvent.click(screen.getByLabelText("Compact header"));
  fireEvent.click(screen.getByText("Import or export a mod"));
  const text = screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Mod JSON" });
  expect(button("Apply mod").disabled).toBe(true);
  click("Export JSON");
  expect(parseMod(text.value)).toEqual({ ...defaults, accent: "ocean", compact: true });
  const shared = { ...defaults, dock: "bottom", height: 55, mono: true, pinned: ["browser"] };
  fireEvent.change(text, { target: { value: JSON.stringify(shared) } });
  click("Apply mod");
  expect(screen.getByRole("status").textContent).toBe("Mod applied.");
  expect(rail()).toEqual(["Browser", "Mods"]);
  expect(divider().getAttribute("aria-valuenow")).toBe("55");
  expect(saved()).toEqual(shared);
  click("Reset layout");
  expect(saved()).toEqual(defaults);
});

it("recovers from corrupted storage and keeps the current layout on an invalid import", async () => {
  localStorage.setItem(key, "{");
  render(<Fixture />);
  await showMods();
  expect(saved()).toEqual(defaults);
  click("fern");
  fireEvent.click(screen.getByText("Import or export a mod"));
  const unsafe = JSON.stringify({ ...defaults, command: "unexpected" });
  fireEvent.change(screen.getByLabelText("Mod JSON"), { target: { value: unsafe } });
  click("Apply mod");
  expect(screen.getByRole("status").textContent).toContain("Invalid mod");
  expect(saved()).toEqual({ ...defaults, accent: "fern" });
});

it.each([
  { version: 2 }, { accent: "other" }, { dock: "float" }, { compact: "true" },
  { mono: undefined }, { pinned: ["files", "files"] }, { pinned: ["unknown"] },
  { width: 24 }, { height: 76 }, { width: "42" },
])("rejects invalid shared layout fields %j", patch => {
  expect(() => parseMod(JSON.stringify({ ...defaults, ...patch }))).toThrow();
});

it("resizes each dock independently with the keyboard, respecting limits and narrow windows", () => {
  localStorage.setItem(key, JSON.stringify({ ...defaults, width: 74, height: 26 }));
  render(<Fixture />);
  const press = (key: string) => fireEvent.keyDown(divider(), { key });
  expect(divider().getAttribute("aria-orientation")).toBe("vertical");
  press("ArrowLeft");
  expect(saved().width).toBe(75);
  press("ArrowRight");
  click("Dock below");
  expect(divider().getAttribute("aria-orientation")).toBe("horizontal");
  press("ArrowDown");
  expect(saved().height).toBe(25);
  press("ArrowUp");
  press("ArrowLeft");
  expect(saved()).toMatchObject({ dock: "bottom", height: 27, width: 73 });
  click("Dock right");
  resizeStage(600);
  expect(divider().getAttribute("aria-valuenow")).toBe("27");
  expect(saved().dock).toBe("right");
  resizeStage(1000);
  expect(divider().getAttribute("aria-valuenow")).toBe("73");
});

it("preserves visited panels on switch and unmounts them on dismissal, clearing zoom", async () => {
  render(<Fixture />);
  click("Terminal");
  const shell = await screen.findByText("Shell instance");
  click("Mods");
  expect(shell.isConnected).toBe(true);
  click("Expand panel");
  expect(screen.queryByRole("separator")).toBeNull();
  click("Close panel");
  expect(shell.isConnected).toBe(false);
  expect(screen.queryByRole("complementary")).toBeNull();
  expect(screen.getByRole("main").textContent).toBe("Chat");
  click("Mods");
  expect(divider()).toBeTruthy();
  click("Mods");
  expect(screen.queryByRole("complementary")).toBeNull();
});

it("adds the TUI once to a legacy default toolbar and respects an explicit unpin", async () => {
  const pinned = defaults.pinned.filter(tool => tool !== "tui");
  localStorage.setItem(key, JSON.stringify({ ...defaults, pinned, accent: "fern" }));
  const app = render(<Fixture />);
  await showMods();
  expect(rail()).toContain("Codypendent TUI");
  expect(saved().accent).toBe("fern");
  fireEvent.click(screen.getByRole("checkbox", { name: "tui" }));
  app.unmount();
  render(<Fixture />);
  expect(rail()).not.toContain("Codypendent TUI");
  expect(saved().pinned).toEqual(pinned);
});
