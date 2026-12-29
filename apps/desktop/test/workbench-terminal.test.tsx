import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { StrictMode } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { isTerminalShared, requestTerminal } from "../src/components/workbench/sharedTerminal.js";
import { Terminal } from "../src/components/workbench/Terminal.js";

const ipc = vi.hoisted(() => ({
  invoke: vi.fn<(command: string, args: Record<string, unknown>) => Promise<unknown>>(),
}));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: ipc.invoke,
  Channel: class { onmessage?: (data: ArrayBuffer) => void; },
}));

class Emulator {
  cols = 80;
  rows = 24;
  options = {};
  focus = vi.fn();
  refresh = vi.fn();
  onSelectionChange = vi.fn(() => ({ dispose: vi.fn() }));
  onWriteParsed = vi.fn(() => ({ dispose: vi.fn() }));
  dispose = vi.fn();
  write = vi.fn((_bytes: Uint8Array, parsed: () => void) => { parsed(); });
  data?: (value: string) => void;
  binary?: (value: string) => void;
  resize?: (size: { cols: number; rows: number }) => void;
  constructor() { instances.push(this); }
  open(host: HTMLElement) { host.appendChild(document.createElement("textarea")); }
  loadAddon() {}
  onData(callback: Emulator["data"]) { this.data = callback; }
  onBinary(callback: Emulator["binary"]) { this.binary = callback; }
  onResize(callback: Emulator["resize"]) { this.resize = callback; }
}
const instances: Emulator[] = [];
vi.mock("@xterm/xterm", () => ({ Terminal: Emulator }));
const fit = vi.fn();
vi.mock("@xterm/addon-fit", () => ({ FitAddon: class { fit = fit; } }));

const calls = (name: string) => ipc.invoke.mock.calls.filter(([command]) => command === name).map(([, args]) => args);
const output = (index = 0) => calls("terminal_open")[index].output as { onmessage(data: ArrayBuffer): void };

beforeEach(() => {
  ipc.invoke.mockReset().mockResolvedValue(undefined);
  instances.length = 0;
  window.__CODY_WORKBENCH_PAGE__ = "trusted-page";
  vi.stubGlobal("matchMedia", () => ({ addEventListener: vi.fn(), removeEventListener: vi.fn() }));
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
});
afterEach(() => {
  delete window.__CODY_WORKBENCH_PAGE__;
  vi.unstubAllGlobals();
});

it("starts only on activation, preserves a shell across tabs and closes it on checkout change or unmount", async () => {
  const view = (repository: string | null, active = true) =>
    <StrictMode><Terminal repository={repository} active={active} /></StrictMode>;
  const pane = render(view(null));
  expect(screen.getByText(/Select a repository/)).toBeTruthy();
  pane.rerender(view("/repo", false));
  expect(ipc.invoke).not.toHaveBeenCalled();
  pane.rerender(view("/repo"));
  await waitFor(() => expect(calls("terminal_open")).toHaveLength(1));
  const first = calls("terminal_open")[0];
  expect(first).toMatchObject({ pageKey: "trusted-page", repository: "/repo", cols: 80, rows: 24 });
  pane.rerender(view("/repo", false));
  pane.rerender(view("/repo"));
  expect(calls("terminal_close")).toHaveLength(0);
  expect(calls("terminal_open")).toHaveLength(1);
  pane.rerender(view("/other"));
  await waitFor(() => expect(calls("terminal_open")).toHaveLength(2));
  expect(calls("terminal_close")[0].id).toBe(first.id);
  expect(instances[0].dispose).toHaveBeenCalledOnce();
  output().onmessage(new Uint8Array([71]).buffer);
  expect(instances[1].write).not.toHaveBeenCalled();
  pane.unmount();
  expect(calls("terminal_close").at(-1)?.id).toBe(calls("terminal_open")[1].id);
});

it("keeps binary output and keyboard input in order, resizes the PTY and restarts only by request", async () => {
  render(<Terminal repository="/repo" active />);
  await waitFor(() => expect(calls("terminal_open")).toHaveLength(1));
  const term = instances[0];
  const packet = new Uint8Array([0xe2, 0x80]);
  output().onmessage(packet.buffer);
  expect(term.write.mock.calls[0][0]).toEqual(packet);
  expect(calls("terminal_ack")).toHaveLength(1);
  term.data?.("é\r");
  term.binary?.("\xff");
  term.resize?.({ cols: 126, rows: 30 });
  await waitFor(() => expect(calls("terminal_write")).toHaveLength(2));
  expect(calls("terminal_write").map(({ data }) => data)).toEqual([[195, 169, 13], [255]]);
  expect(calls("terminal_resize")[0]).toMatchObject({ cols: 126, rows: 30 });
  act(() => output().onmessage(new ArrayBuffer(0)));
  expect(screen.getByRole("status").textContent).toContain("Shell exited");
  expect(calls("terminal_open")).toHaveLength(1);
  fireEvent.click(screen.getByRole("button", { name: "Restart terminal" }));
  await waitFor(() => expect(calls("terminal_open")).toHaveLength(2));
  expect(calls("terminal_open")[0].id).not.toBe(calls("terminal_open")[1].id);
});

it("rejects an untrusted document before requesting native access", async () => {
  delete window.__CODY_WORKBENCH_PAGE__;
  render(<Terminal repository="/repo" active />);
  expect((await screen.findByRole("status")).textContent).toContain("desktop app");
  expect(ipc.invoke).not.toHaveBeenCalled();
});

it("closes a session even when the tab closes before native startup finishes", async () => {
  let finish!: () => void;
  ipc.invoke.mockReturnValueOnce(new Promise<void>((resolve) => { finish = resolve; }));
  const pane = render(<Terminal repository="/repo" active />);
  await waitFor(() => expect(calls("terminal_open")).toHaveLength(1));
  const id = calls("terminal_open")[0].id;
  instances[0].data?.("stale input");
  pane.unmount();
  await act(async () => finish());
  expect(calls("terminal_close").at(-1)?.id).toBe(id);
  expect(calls("terminal_write")).toHaveLength(0);
});

it("shares only new output, withholds commands until confirmed and revokes on checkout change", async () => {
  const pane = render(<Terminal repository="/repo" active />);
  const share = await screen.findByRole("button", { name: "Share with agent" });
  const emit = (text: string) => output().onmessage(new TextEncoder().encode(text).buffer);
  emit("previous output");
  expect(isTerminalShared("/repo")).toBe(false);
  fireEvent.click(share);
  expect(isTerminalShared("/repo")).toBe(true);
  await expect(requestTerminal("/other", { action: "read" })).rejects.toThrow("Share");
  emit("new output");
  expect(await requestTerminal("/repo", { action: "read" })).toEqual({ output: "new output", submitted: false });
  let run!: ReturnType<typeof requestTerminal>;
  act(() => { run = requestTerminal("/repo", { action: "run", command: "pwd" }); });
  expect(screen.getByText("pwd")).toBeTruthy();
  expect(calls("terminal_write")).toHaveLength(0);
  fireEvent.click(screen.getByRole("button", { name: "Run command" }));
  expect((await run).submitted).toBe(true);
  expect(calls("terminal_write")[0].data).toEqual([112, 119, 100, 13]);
  pane.rerender(<Terminal repository="/other" active />);
  expect(isTerminalShared("/repo")).toBe(false);
  expect(isTerminalShared("/other")).toBe(false);
});

it("blocks control characters, requires confirmation to interrupt and cancels revoked requests", async () => {
  render(<Terminal repository="/repo" active />);
  fireEvent.click(await screen.findByRole("button", { name: "Share with agent" }));
  await expect(requestTerminal("/repo", { action: "run", command: "pwd\rwhoami" })).rejects.toThrow("single");
  let request!: ReturnType<typeof requestTerminal>;
  act(() => { request = requestTerminal("/repo", { action: "interrupt" }); });
  expect(calls("terminal_write")).toHaveLength(0);
  fireEvent.click(screen.getByRole("button", { name: "Interrupt process" }));
  await request;
  expect(calls("terminal_write")[0].data).toEqual([3]);
  act(() => { request = requestTerminal("/repo", { action: "run", command: "ls" }); });
  fireEvent.click(screen.getByRole("button", { name: "Stop sharing" }));
  await expect(request).rejects.toThrow("declined");
  expect(calls("terminal_write")).toHaveLength(1);
  expect(screen.queryByText("ls")).toBeNull();
});

it("revokes sharing and pending input on chat change without killing the user's shell", async () => {
  const pane = render(<Terminal repository="/repo" sessionId="first" active />);
  fireEvent.click(await screen.findByRole("button", { name: "Share with agent" }));
  let request!: ReturnType<typeof requestTerminal>;
  act(() => { request = requestTerminal("/repo", { action: "run", command: "ls" }); });
  pane.rerender(<Terminal repository="/repo" sessionId="next" active />);
  await expect(request).rejects.toThrow("declined");
  expect(isTerminalShared("/repo")).toBe(false);
  expect(calls("terminal_write")).toHaveLength(0);
  expect(calls("terminal_close")).toHaveLength(0);
  expect(calls("terminal_open")).toHaveLength(1);
});

it("never submits a user's draft line and cancels an agent command when the user types", async () => {
  render(<Terminal repository="/repo" sessionId="chat" active />);
  const share = await screen.findByRole("button", { name: "Share with agent" });
  const term = instances[0];
  term.data?.("echo user-");
  fireEvent.click(share);
  const run = () => requestTerminal("/repo", { action: "run", command: "pwd" });
  await expect(run()).rejects.toThrow("current terminal input");
  let request!: ReturnType<typeof requestTerminal>;
  act(() => { request = requestTerminal("/repo", { action: "interrupt" }); });
  fireEvent.click(screen.getByRole("button", { name: "Interrupt process" }));
  await request;
  act(() => { request = run(); });
  act(() => { term.data?.("local"); });
  await expect(request).rejects.toThrow("declined");
  expect(screen.queryByText("pwd")).toBeNull();
  term.data?.("\r");
  await waitFor(() => expect(calls("terminal_write")).toHaveLength(4));
  expect(calls("terminal_write").map(call => String.fromCharCode(...call.data as number[])))
    .toEqual(["echo user-", "\x03", "local", "\r"]);
  expect(calls("terminal_close")).toHaveLength(0);
});

it("revoking a queued approval keeps the local shell usable", async () => {
  render(<Terminal repository="/repo" sessionId="chat" active />);
  fireEvent.click(await screen.findByRole("button", { name: "Share with agent" }));
  let release!: () => void;
  ipc.invoke.mockReturnValueOnce(new Promise<void>(done => { release = done; }));
  instances[0].data?.("echo local\r");
  await waitFor(() => expect(calls("terminal_write")).toHaveLength(1));
  let request!: ReturnType<typeof requestTerminal>;
  act(() => { request = requestTerminal("/repo", { action: "run", command: "pwd" }); });
  fireEvent.click(screen.getByRole("button", { name: "Run command" }));
  await Promise.resolve();
  fireEvent.click(screen.getByRole("button", { name: "Stop sharing" }));
  release();
  await expect(request).rejects.toThrow("sharing ended");
  instances[0].data?.("next");
  await waitFor(() => expect(calls("terminal_write")).toHaveLength(2));
  expect(calls("terminal_write")[1].data).toEqual([110, 101, 120, 116]);
  expect(calls("terminal_close")).toHaveLength(0);
});

it("retains named split shells across remounts and detaches sharing on a checkout change", async () => {
  const {closeShells} = await import("../src/components/workbench/shellPool.js");
  const pane = (root:string) => <Terminal persist active repository={root} sessionId="a" />;
  const app = render(pane("/one"));
  await screen.findByText("Share with agent");
  fireEvent.click(screen.getByLabelText("Rename Shell 1"));
  const name = screen.getByLabelText("Terminal name");
  fireEvent.change(name,{target:{value:"Server"}});
  fireEvent.keyDown(name,{key:"Enter"});
  fireEvent.click(screen.getByLabelText("Split terminal"));
  await waitFor(()=>expect(calls("terminal_open")).toHaveLength(2));
  expect(screen.getAllByRole("region",{name:"Terminal"})).toHaveLength(2);
  fireEvent.click(screen.getAllByText("Share with agent")[0]);
  expect(isTerminalShared("/one")).toBe(true);
  app.rerender(pane("/two"));
  await waitFor(()=>expect(calls("terminal_open")).toHaveLength(3));
  expect(isTerminalShared("/one")).toBe(false);
  expect(screen.queryByText("Server")).toBeNull();
  app.unmount();
  const again = render(pane("/one"));
  expect(await screen.findByText("Server")).toBeTruthy();
  expect(screen.getAllByRole("region",{name:"Terminal"})).toHaveLength(2);
  expect(calls("terminal_close")).toHaveLength(0);
  expect(calls("terminal_open")).toHaveLength(3);
  fireEvent.click(screen.getByLabelText("End Server"));
  expect(calls("terminal_close")).toHaveLength(1);
  again.unmount();
  act(()=>{closeShells("/one");closeShells("/two");});
  expect(calls("terminal_close")).toHaveLength(3);
});

it("keeps at most one active sharing grant across split shells", async () => {
  render(<Terminal active repository="/repo" sessionId="id" />);
  await screen.findByText("Share with agent");
  fireEvent.click(screen.getByLabelText("Split terminal"));
  await waitFor(()=>expect(screen.getAllByText("Share with agent")).toHaveLength(2));
  fireEvent.click(screen.getAllByText("Share with agent")[0]);
  fireEvent.click(screen.getByText("Share with agent"));
  output(0).onmessage(new TextEncoder().encode("private").buffer);
  output(1).onmessage(new TextEncoder().encode("public").buffer);
  expect(screen.getAllByText("Stop sharing")).toHaveLength(1);
  expect((await requestTerminal("/repo",{action:"read"})).output).toBe("public");
});

it("uses a separate private PTY for remote development and closes it on disconnect",async()=>{
  const { Environments } = await import("../src/components/workbench/Environments.js");
  render(<Environments active repository="/example"/>);
  fireEvent.click(screen.getByText("SSH"));
  fireEvent.change(screen.getByLabelText("SSH host or alias"),{target:{value:"dev@build"}});
  fireEvent.click(screen.getByText("Open shell"));
  expect(calls("terminal_open")).toHaveLength(0);
  fireEvent.click(screen.getByText("Connect"));
  await waitFor(()=>expect(calls("terminal_open")).toHaveLength(1));
  const [request] = calls("terminal_open");
  expect(request.remote).toEqual({kind:"ssh",target:"dev@build"});
  expect(screen.queryByText("Share with agent")).toBeNull();
  fireEvent.click(screen.getByText("Disconnect"));
  await waitFor(()=>expect(calls("terminal_close")[0].id).toBe(request.id));
});

it("fits a covered window even when animation frames stop and restores without stealing focus", async () => {
  let resized!: () => void;
  vi.stubGlobal("ResizeObserver", class {
    constructor(cb: () => void) { resized = cb; }
    observe() {}
    disconnect() {}
  });
  const pane = render(<Terminal repository="/repo" active />);
  await waitFor(() => expect(calls("terminal_open")).toHaveLength(1));
  const term = instances[0];
  const host = pane.container.querySelector(".workbench-terminal-host")!;
  Object.defineProperties(host, { clientWidth: { value: 800 }, clientHeight: { value: 400 } });
  fit.mockClear();
  term.focus.mockClear();
  const held = vi.spyOn(window, "requestAnimationFrame").mockReturnValue(123);
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  try {
    resized();
    resized();
    expect(fit).not.toHaveBeenCalled();
    act(() => vi.advanceTimersByTime(100));
    expect(fit).toHaveBeenCalledTimes(1);
    resized();
    fireEvent.focus(window);
    expect(term.refresh).toHaveBeenCalledWith(0, 23);
    expect(fit).toHaveBeenCalledTimes(2);
    expect(term.focus).not.toHaveBeenCalled();
    expect(calls("terminal_open")).toHaveLength(1);
    resized();
    pane.unmount();
    fireEvent.focus(window);
    act(() => vi.advanceTimersByTime(100));
    expect(fit).toHaveBeenCalledTimes(2);
    expect(term.refresh).toHaveBeenCalledTimes(1);
  } finally {
    held.mockRestore();
    vi.useRealTimers();
  }
});
