import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { StrictMode } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Terminal } from "../src/components/workbench/Terminal.js";
import { requestTerminal } from "../src/components/workbench/sharedTerminal.js";

const invoke = vi.hoisted(() => vi.fn<(name: string, args: Record<string, unknown>) => Promise<void>>());
vi.mock("@tauri-apps/api/core", () => ({ invoke, Channel: class {} }));

const calls = (name: string) => invoke.mock.calls.filter(([command]) => name === command).map(([, args]) => args);
const open = () => calls("terminal_open");
const channel = (i: number) => open()[i].output as { onmessage(data: ArrayBuffer): void };

beforeEach(() => {
  invoke.mockReset().mockResolvedValue(undefined);
  window.__CODY_WORKBENCH_PAGE__ = "trusted-page";
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
  vi.stubGlobal("matchMedia", () => ({
    matches: false, addEventListener: vi.fn(), removeEventListener: vi.fn(), addListener: vi.fn(), removeListener: vi.fn(),
  }));
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
});

afterEach(() => {
  delete window.__CODY_WORKBENCH_PAGE__;
  delete document.documentElement.dataset.theme;
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

it("starts a private TUI on demand alongside the shell and retains it while hidden", async () => {
  const view = (active: boolean) => <StrictMode>
    <Terminal repository="/repo" active={!active} />
    <Terminal repository="/repo" active={active} program="tui" sessionId="current" />
  </StrictMode>;
  document.documentElement.dataset.theme = "light";
  const pane = render(view(false));
  fireEvent.click(await screen.findByText("Share with agent"));
  expect(open()).toHaveLength(1);
  expect(open()[0]).not.toHaveProperty("program");
  expect(open()[0]).not.toHaveProperty("theme");
  pane.rerender(view(true));
  const tui = within(screen.getByRole("region", { name: "Codypendent TUI" }));
  await tui.findByLabelText("Codypendent TUI input");
  expect(open()[1]).toMatchObject({ repository: "/repo", pageKey: "trusted-page", program: "tui", theme: "light" });
  expect(open()[1].id).not.toBe(open()[0].id);
  expect(tui.queryByText("Share with agent")).toBeNull();
  channel(0).onmessage(new TextEncoder().encode("shell output").buffer);
  channel(1).onmessage(new TextEncoder().encode("private TUI").buffer);
  expect((await requestTerminal("/repo", { action: "read" })).output).toBe("shell output");
  await waitFor(() => expect(calls("terminal_ack")).toHaveLength(2));
  pane.rerender(view(false));
  pane.rerender(view(true));
  expect(open()).toHaveLength(2);
  expect(calls("terminal_close")).toHaveLength(0);
  pane.unmount();
  expect(calls("terminal_close").map(p => p.id)).toEqual(open().map(p => p.id));
});

it("keeps escape and Ctrl shortcuts inside xterm and sends Shift+Enter as a line break", async () => {
  render(<Terminal repository="/repo" active program="tui" />);
  const input = await screen.findByLabelText("Codypendent TUI input");
  const globalKey = vi.fn();
  window.addEventListener("keydown", globalKey);
  try {
    fireEvent.keyDown(input, { key: "Escape", keyCode: 27 });
    fireEvent.keyDown(input, { key: "k", keyCode: 75, ctrlKey: true });
    fireEvent.keyDown(input, { key: "Enter", keyCode: 13, shiftKey: true });
    fireEvent.keyDown(input, { key: "Enter", keyCode: 13 });
    fireEvent.keyDown(input, { key: "c", keyCode: 67, ctrlKey: true });
  } finally {
    window.removeEventListener("keydown", globalKey);
  }
  expect(globalKey).not.toHaveBeenCalled();
  await waitFor(() => expect(calls("terminal_write")).toHaveLength(5));
  const inputBytes = calls("terminal_write").map(p => String.fromCharCode(...p.data as number[]));
  expect(inputBytes).toEqual(["\x1b", "\x0b", "\x1b[13;2u", "\r", "\x03"]);
});

it("uses the system appearance on launch, then reads the current theme on manual restart", async () => {
  render(<Terminal repository="/repo" active program="tui" />);
  await waitFor(() => expect(open()).toHaveLength(1));
  expect(open()[0].theme).toBe("dark");
  document.documentElement.dataset.theme = "light";
  act(() => channel(0).onmessage(new ArrayBuffer(0)));
  expect(screen.getByRole("status").textContent).toContain("Codypendent TUI exited.");
  expect(open()).toHaveLength(1);
  fireEvent.click(screen.getByRole("button", { name: "Restart TUI" }));
  await waitFor(() => expect(open()).toHaveLength(2));
  expect(open()[1].id).not.toBe(open()[0].id);
  expect(open()[1].theme).toBe("light");
});

it("hands the selected chat to a new TUI only after confirmation and returns its actual session", async () => {
  const onOpenSession = vi.fn();
  render(<Terminal active repository="/repo" program="tui" sessionId="chosen" onOpenSession={onOpenSession}/>);
  fireEvent.click(await screen.findByRole("button", { name: "Continue desktop chat here" }));
  expect(open()).toHaveLength(1);
  expect(open()[0].resume).toBeUndefined();
  fireEvent.click(screen.getByText("Restart on this chat"));
  await waitFor(()=>expect(open()).toHaveLength(2));
  expect(open()[1].resume).toBe("chosen");
  invoke.mockImplementation(async (name)=>{if(name==="tui_session")return "other" as never;});
  fireEvent.click(await screen.findByRole("button", { name: "Open TUI chat in desktop" }));
  await waitFor(()=>expect(onOpenSession).toHaveBeenCalledWith("other"));
  expect(calls("tui_session")[0]).toMatchObject({id:open()[1].id,repository:"/repo",pageKey:"trusted-page"});
  expect(calls("terminal_write")).toHaveLength(0);
});
