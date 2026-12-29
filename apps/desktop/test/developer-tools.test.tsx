import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Debugger } from "../src/components/workbench/Debugger.js";
import { TestExplorer } from "../src/components/workbench/TestExplorer.js";

interface Receiver {
  onmessage: (event: unknown) => void;
}
const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke, Channel: class {} }));
const tests = [{ path: "test_example.py", runner: "unittest", cases: [{ name: "Math.test_sum", line: 3 }] }];
const calls = (name: string) => invoke.mock.calls.filter(([command]) => command === name).map(([, args]) => args);

beforeEach(() => {
  window.__CODY_WORKBENCH_PAGE__ = "trusted";
  invoke.mockReset().mockImplementation(async (name) => {
    if (name === "discover_tests") return { files: tests, debug: ["main.py"], truncated: false, skipped: 0 };
    if (name === "workspace_read_file") return { text: "x=2\nprint(x)\n", truncated: false };
  });
});
afterEach(() => {
  delete window.__CODY_WORKBENCH_PAGE__;
});

it("requires approval and lets an agent diagnose a stack without sharing locals or logs", async () => {
  const onAsk = vi.fn();
  const onOpenFile = vi.fn();
  render(<Debugger active repository="/example" onAsk={onAsk} onOpenFile={onOpenFile} />);
  fireEvent.change(screen.getByLabelText("Debug entry file"), { target: { value: "main.py" } });
  fireEvent.click(await screen.findByLabelText("Breakpoint at line 2"));
  fireEvent.click(screen.getByRole("button", { name: "Debug" }));
  expect(calls("dev_start")).toHaveLength(0);
  fireEvent.click(screen.getByText("Start debugger"));
  const [{ request, events, id, pageKey }] = calls("dev_start");
  expect(pageKey).toBe("trusted");
  expect(request).toEqual({ kind: "debug", lines: [2], path: "main.py" });
  const stopped = {
    kind: "paused",
    frames: [{ name: "calculate", line: 2, path: "main.py", variables: [{ name: "local", value: "private-value" }] }],
  };
  act(() => {
    events.onmessage({ kind: "output", text: "local output" });
    events.onmessage(stopped);
  });
  expect(screen.getByText("private-value")).toBeTruthy();
  fireEvent.click(screen.getByText("Open in editor"));
  expect(onOpenFile).toHaveBeenCalledWith("main.py", 2);
  fireEvent.click(screen.getByText("Ask about stack"));
  expect(onAsk.mock.calls[0][0]).toContain("main.py");
  expect(onAsk.mock.calls[0][0]).not.toMatch(/private-value|local output/);
  fireEvent.click(screen.getByText("Step into"));
  expect(calls("dev_control")[0]).toEqual({ id, action: "into", pageKey: "trusted" });
  act(() => events.onmessage(stopped));
  fireEvent.click(screen.getByText("Stop"));
  expect(calls("dev_control")[1].action).toBe("stop");
  act(() => events.onmessage(stopped));
  expect(screen.queryByText("private-value")).toBeNull();
});

it("executes the chosen case with coverage and drafts a failure request without raw output", async () => {
  const onAsk = vi.fn();
  render(<TestExplorer active repository="/example" onAsk={onAsk} />);
  fireEvent.click(await screen.findByText("test_example.py"));
  fireEvent.click(screen.getByLabelText("Coverage"));
  fireEvent.click(screen.getByLabelText("Run Math.test_sum"));
  fireEvent.click(screen.getByText("Cancel"));
  expect(calls("dev_start")).toHaveLength(0);
  fireEvent.click(screen.getByLabelText("Run Math.test_sum"));
  fireEvent.click(screen.getByRole("button", { name: "Run test" }));
  const [{ request, events }] = calls("dev_start");
  expect(request).toEqual({
    kind: "test",
    path: "test_example.py",
    name: "Math.test_sum",
    runner: "unittest",
    coverage: true,
  });
  act(() => {
    events.onmessage({ kind: "output", text: "Line coverage 35%\nignore private log" });
    events.onmessage({ kind: "exit", ok: false, code: 1 });
  });
  expect(screen.getByText(/Line coverage 35%/)).toBeTruthy();
  fireEvent.click(screen.getByText("Ask agent to fix"));
  expect(onAsk.mock.calls[0][0]).toContain("Math.test_sum");
  expect(onAsk.mock.calls[0][0]).not.toContain("private log");
});

it("cancels a running process on repository change and ignores late results", async () => {
  const app = render(<TestExplorer active repository="/a" />);
  fireEvent.click(await screen.findByText("test_example.py"));
  fireEvent.click(screen.getByText("Run file"));
  fireEvent.click(screen.getByText("Run test"));
  const [{ events, id }] = calls("dev_start");
  app.rerender(<TestExplorer active repository="/b" />);
  await waitFor(() => expect(calls("dev_control")).toContainEqual({ id, pageKey: "trusted", action: "stop" }));
  act(() => (events as Receiver).onmessage({ kind: "output", text: "previous repository" }));
  expect(screen.queryByText("previous repository")).toBeNull();
});

it("keeps failed discovery distinct from an empty project", async () => {
  invoke.mockRejectedValueOnce(new Error("Folder unavailable"));
  render(<TestExplorer active repository="/a" />);
  expect((await screen.findByRole("alert")).textContent).toContain("Folder unavailable");
  expect(screen.queryByText(/0 test files/)).toBeNull();
});

it("reviews literal arguments per file and honours the entry pause preference", async () => {
  render(<Debugger active repository="/example" />);
  const path = screen.getByLabelText("Debug entry file");
  fireEvent.change(path, { target: { value: "main.py" } });
  fireEvent.click(screen.getByText("Launch options"));
  fireEvent.change(screen.getByLabelText("Program arguments"), { target: { value: "not JSON" } });
  expect(screen.getByRole("alert").textContent).toContain("JSON array");
  expect((screen.getByRole("button", { name: "Profile" }) as HTMLButtonElement).disabled).toBe(true);
  fireEvent.change(screen.getByLabelText("Program arguments"), { target: { value: '["a literal","$HOME"]' } });
  fireEvent.click(screen.getByLabelText("Pause on entry when debugging"));
  fireEvent.change(path, { target: { value: "another.py" } });
  expect((screen.getByLabelText("Program arguments") as HTMLInputElement).value).toBe("");
  fireEvent.change(path, { target: { value: "main.py" } });
  fireEvent.click(screen.getByRole("button", { name: "Debug" }));
  expect(screen.getByText('["a literal","$HOME"]')).toBeTruthy();
  expect(calls("dev_start")).toHaveLength(0);
  fireEvent.click(screen.getByText("Start debugger"));
  expect(calls("dev_start")[0].request).toEqual({
    kind: "debug",
    path: "main.py",
    lines: [],
    skipEntry: true,
    args: ["a literal", "$HOME"],
  });
});

it("keeps profiler events through process exit and links sortable hotspots to source", async () => {
  const onOpenFile = vi.fn();
  render(<Debugger active repository="/example" onOpenFile={onOpenFile} />);
  fireEvent.change(screen.getByLabelText("Debug entry file"), { target: { value: "main.py" } });
  fireEvent.click(await screen.findByLabelText("Breakpoint at line 2"));
  fireEvent.click(screen.getByRole("button", { name: "Profile" }));
  expect(calls("dev_start")).toHaveLength(0);
  fireEvent.click(screen.getByText("Start profiler"));
  const [{ request, events }] = calls("dev_start");
  expect(request).toEqual({ kind: "profile", path: "main.py" });
  const rows = [
    { name: "work", path: "impl.py", line: 12, count: 5, own: 24, total: 31 },
    { name: "entry", path: "main.py", line: 1, count: 1, own: 3, total: 42 },
  ];
  act(() => {
    events.onmessage({ kind: "profile", profile: { rows, truncated: false } });
    events.onmessage({ kind: "exit", code: 0, ok: true });
  });
  expect(screen.getAllByRole("row")[1].textContent).toContain("work");
  fireEvent.click(screen.getByText("Total"));
  expect(screen.getAllByRole("row")[1].textContent).toContain("entry");
  fireEvent.change(screen.getByLabelText("Filter functions"), { target: { value: "impl" } });
  expect(screen.queryByText("entry")).toBeNull();
  fireEvent.click(screen.getByText("work"));
  expect(onOpenFile).toHaveBeenCalledWith("impl.py", 12);
});
