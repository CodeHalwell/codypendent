import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { RunTasks, splitArguments } from "../src/components/workbench/RunTasks.js";
import { Dependencies } from "../src/components/workbench/Dependencies.js";
import { Debugger } from "../src/components/workbench/Debugger.js";
import { Environments } from "../src/components/workbench/Environments.js";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke, Channel: class {} }));
const calls = (command: string) => invoke.mock.calls.filter(([name]) => name === command).map(([, args]) => args);
const enter = (label: string, value: string) => fireEvent.change(screen.getByLabelText(label), { target: { value } });
const click = (name: string) => fireEvent.click(screen.getByRole("button", { name }));

beforeEach(() => {
  window.__CODY_WORKBENCH_PAGE__ = "trusted";
  invoke.mockReset().mockImplementation(async (name) => {
    if (name === "discover_project_tools")
      return {
        manifests: [
          {
            path: "app/package.json",
            manager: "npm",
            tasks: ["build"],
            packages: [{ name: "sample", version: "1.2", dev: true }],
          },
        ],
        warnings: [],
        truncated: false,
      };
    if (name === "discover_tests") return { debug: ["loop.py"], files: [] };
    if (name === "workspace_read_file") return { text: "for i in range(3):\n    print(i)", truncated: false };
  });
});
afterEach(() => {
  delete window.__CODY_WORKBENCH_PAGE__;
  localStorage.removeItem("codypendent.configurations./example");
});

it("handles quoted arguments as literals and rejects unfinished input", () => {
  expect(splitArguments('"a b" foo\\ bar $HOME ; ""')).toEqual(["a b", "foo bar", "$HOME", ";", ""]);
  expect(splitArguments("'oops")).toBeNull();
});

it("allows editing, saving and running discovered tasks only after confirmation", async () => {
  const pane = render(<RunTasks active repository="/example" />);
  fireEvent.click(await screen.findByText("Configure"));
  expect(screen.getByLabelText("Working directory")).toHaveProperty("value", "app");
  enter("Arguments", 'run build -- "a b"');
  click("Save");
  click("New");
  enter("Load configuration", "0");
  click("Run");
  expect(calls("dev_start")).toHaveLength(0);
  click("Run command");
  const [{ request, id }] = calls("dev_start");
  expect(request).toEqual({ kind: "task", path: "app", program: "npm", args: ["run", "build", "--", "a b"] });
  pane.rerender(<RunTasks active repository="/other" />);
  expect(calls("dev_control")[0]).toMatchObject({ id, action: "stop" });
  expect(screen.getByLabelText("Configuration name")).toHaveProperty("value", "");
  await screen.findByText("Configure");
});

it("previews dependency operations, rejects options and refreshes after a run", async () => {
  render(<Dependencies active repository="/example" />);
  await screen.findByText("sample");
  click("Remove");
  expect(screen.getByText("npm uninstall sample")).toBeTruthy();
  click("Cancel");
  expect(calls("dev_start")).toHaveLength(0);
  enter("Package to add", "--help");
  expect(screen.getByText("Add package")).toHaveProperty("disabled", true);
  enter("Package to add", "@org/sample@2");
  fireEvent.click(screen.getByLabelText("Dev"));
  click("Add package");
  click("Run command");
  const [{ request, events }] = calls("dev_start");
  expect(request.args).toEqual(["install", "--save-dev", "@org/sample@2"]);
  act(() => events.onmessage({ kind: "exit", ok: true, code: 0 }));
  await waitFor(() => expect(calls("discover_project_tools")).toHaveLength(2));
});

it("previews docker actions and rejects injected SSH targets", () => {
  render(<Environments active repository="/example" />);
  enter("Container name or ID", "web-1");
  click("Logs");
  expect(screen.getByText("docker logs --tail 150 web-1")).toBeTruthy();
  click("Cancel");
  click("SSH");
  enter("SSH host or alias", "-oProxyCommand=x");
  expect(screen.getByText("Open shell")).toHaveProperty("disabled", true);
  enter("SSH host or alias", "dev@example");
  enter("Port", "2222");
  click("Open shell");
  expect(screen.getByText("ssh -t -p 2222 -- dev@example")).toBeTruthy();
  click("Cancel");
  expect(invoke).not.toHaveBeenCalled();
});

it("sends conditions and displays watches for the paused frame", async () => {
  render(<Debugger active repository="/example" />);
  enter("Debug entry file", "loop.py");
  fireEvent.click(await screen.findByLabelText("Breakpoint at line 2"));
  enter("Condition at line 2", "i >= 1");
  enter("Watch expression", "i + 1");
  click("Add watch");
  click("Debug");
  click("Start debugger");
  const [{ request, events }] = calls("dev_start");
  expect(request).toMatchObject({ lines: [2], conditions: { "2": "i >= 1" }, watches: ["i + 1"] });
  act(() =>
    events.onmessage({
      kind: "paused",
      frames: [
        {
          name: "main",
          line: 2,
          path: "loop.py",
          variables: [],
          watches: [{ name: "i + 1", value: "3" }],
        },
      ],
    }),
  );
  expect(screen.getByText("Watches")).toBeTruthy();
  expect(screen.getByText("i + 1")).toBeTruthy();
});

it("requires approval before mounting a project in a development container", () => {
  render(<Environments active repository="/sample project" />);
  enter("Local image", "--privileged");
  expect(screen.getByText("Mount project")).toHaveProperty("disabled", true);
  enter("Local image", "node:22");
  click("Mount project");
  expect(screen.getByText(/--pull=never/).textContent).toContain("src=/sample project,dst=/workspace");
  expect(screen.getByText(/Changes persist/)).toBeTruthy();
  click("Cancel");
  expect(invoke).not.toHaveBeenCalled();
});

it("uses the dev group when removing development requirements", async () => {
  invoke.mockResolvedValueOnce({
    manifests: [
      { path: "pyproject.toml", manager: "uv", packages: [{ name: "pytest", dev: true, version: "" }], tasks: [] },
    ],
    warnings: [],
    truncated: false,
  });
  render(<Dependencies active repository="/example" />);
  await screen.findByText("pytest");
  click("Remove");
  expect(screen.getByText("uv remove --dev pytest")).toBeTruthy();
});

it("restores conditions per entry file and clears them when removing the breakpoint", async () => {
  render(<Debugger active repository="/example" />);
  enter("Debug entry file", "loop.py");
  fireEvent.click(await screen.findByLabelText("Breakpoint at line 2"));
  enter("Condition at line 2", "i >= 2");
  enter("Debug entry file", "other.py");
  fireEvent.click(await screen.findByLabelText("Breakpoint at line 2"));
  expect(screen.getByLabelText("Condition at line 2")).toHaveProperty("value", "");
  enter("Condition at line 2", "i < 0");
  enter("Debug entry file", "loop.py");
  expect(await screen.findByLabelText("Condition at line 2")).toHaveProperty("value", "i >= 2");
  const line = await screen.findByLabelText("Breakpoint at line 2");
  fireEvent.click(line);
  fireEvent.click(line);
  expect(screen.getByLabelText("Condition at line 2")).toHaveProperty("value", "");
});

it("keeps workspace-level Cargo declarations out of package mutation actions", async () => {
  invoke.mockResolvedValueOnce({
    manifests: [
      {
        path: "Cargo.toml",
        manager: "cargo",
        virtual_workspace: true,
        packages: [{ name: "shared", version: "1", workspace: true }],
        tasks: [],
      },
    ],
    warnings: [],
    truncated: false,
  });
  render(<Dependencies active repository="/example" />);
  await screen.findByText("shared");
  expect(screen.getByText("workspace")).toBeTruthy();
  expect(screen.queryByText("Remove")).toBeNull();
  expect(screen.queryByText("Add package")).toBeNull();
  click("Update");
  expect(screen.getByText("cargo update -p shared")).toBeTruthy();
});

it.each([
  [true, "upgrade"],
  [false, "up"],
] as const)("uses the matching Yarn update command, classic=%s", async (classic, action) => {
  invoke.mockResolvedValueOnce({
    manifests: [
      {
        path: "package.json",
        manager: "yarn",
        yarn_classic: classic,
        packages: [{ name: "sample", version: "1" }],
        tasks: [],
      },
    ],
    warnings: [],
    truncated: false,
  });
  render(<Dependencies active repository="/example" />);
  await screen.findByText("sample");
  click("Update");
  expect(screen.getByText("yarn " + action + " sample")).toBeTruthy();
  expect(calls("dev_start")).toHaveLength(0);
});

it("requires a separate reviewed uv venv command before a requirements install", async () => {
  const catalogue = (venv: string) => ({
    manifests: [{ path: "app/requirements.txt", manager: "uv", venv, packages: [], tasks: [] }],
    warnings: [],
    truncated: false,
  });
  invoke.mockResolvedValueOnce(catalogue("missing"));
  render(<Dependencies active repository="/example" />);
  fireEvent.click(await screen.findByText("Create virtual environment"));
  expect(screen.getByText("uv venv .venv")).toBeTruthy();
  expect(screen.queryByText("Install packages")).toBeNull();
  expect(calls("dev_start")).toHaveLength(0);
  click("Run command");
  const [{ request, events }] = calls("dev_start");
  expect(request).toMatchObject({ program: "uv", path: "app", args: ["venv", ".venv"] });
  invoke.mockResolvedValueOnce(catalogue("ready"));
  act(() => events.onmessage({ kind: "exit", ok: true, code: 0 }));
  fireEvent.click(await screen.findByText("Install packages"));
  expect(screen.getByText("uv pip install --python .venv -r requirements.txt")).toBeTruthy();
  expect(calls("dev_start")).toHaveLength(1);
});

it("never offers to replace an unverified .venv", async () => {
  invoke.mockResolvedValueOnce({
    manifests: [{ path: "requirements.txt", manager: "uv", venv: "blocked", packages: [], tasks: [] }],
    warnings: [],
    truncated: false,
  });
  render(<Dependencies active repository="/example" />);
  expect((await screen.findByRole("alert")).textContent).toContain("Cannot verify");
  expect(screen.queryByText("Create virtual environment")).toBeNull();
  expect(screen.queryByText("Install packages")).toBeNull();
});

it("keeps the launch target while setting conditional breakpoints in a separate source file", async () => {
  render(<Debugger active repository="/example" />);
  enter("Debug entry file", "main.py");
  enter("Breakpoint source file", "../external.py");
  expect(screen.getByRole("button", { name: "Show source" })).toHaveProperty("disabled", true);
  enter("Breakpoint source file", "worker.cjs");
  expect(screen.getByRole("button", { name: "Show source" })).toHaveProperty("disabled", true);
  enter("Breakpoint source file", "lib/worker.py");
  click("Show source");
  fireEvent.click(await screen.findByLabelText("Breakpoint at line 2"));
  enter("Condition at line 2", "i == 2");
  expect(screen.getByLabelText("Debug entry file")).toHaveProperty("value", "main.py");
  fireEvent.click(screen.getByRole("button", { name: /Entry · main.py/ }));
  expect((await screen.findByLabelText("Breakpoint at line 2")).getAttribute("aria-pressed")).toBe("false");
  click("Debug");
  expect(screen.getByText(/Breakpoints in/).textContent).toContain("lib/worker.py");
  expect(calls("dev_start")).toHaveLength(0);
  click("Start debugger");
  const [{ request, events }] = calls("dev_start");
  expect(request).toEqual({
    kind: "debug",
    path: "main.py",
    lines: [],
    modules: [{ path: "lib/worker.py", lines: [2], conditions: { 2: "i == 2" } }],
  });
  act(() =>
    events.onmessage({ kind: "paused", frames: [{ path: "lib/worker.py", name: "worker", line: 2, variables: [] }] }),
  );
  expect((await screen.findByLabelText("Breakpoint at line 2")).getAttribute("aria-pressed")).toBe("true");
  click("Stop");
  click("Clear breakpoints (1)");
  expect(screen.queryByText(/Clear breakpoints/)).toBeNull();
});

it("imports dev container image settings without running config commands or publishing public ports", async () => {
  render(<Environments active repository="/example" />);
  fireEvent.click(screen.getByText("Import devcontainer.json"));
  expect(invoke).not.toHaveBeenCalled();
  invoke.mockResolvedValueOnce({
    truncated: false,
    text: `{
    "image":"node:22", // local image
    "postCreateCommand": "do-not-run",
    "runArgs":["--privileged"],
    "custom":"https://example.invalid/foo,}",
    "forwardPorts":[3000, /* local */ 8080,],
  }`,
  });
  click("Read configuration");
  fireEvent.click(await screen.findByText("Use settings"));
  expect(calls("workspace_read_file")[0].path).toBe(".devcontainer/devcontainer.json");
  expect(screen.getByLabelText("Read-only checkout")).toHaveProperty("checked", true);
  click("Mount project");
  const preview = screen.getByText(/--pull=never/).textContent;
  expect(preview).toContain("dst=/workspace,readonly");
  expect(preview).toContain("--publish 127.0.0.1:3000:3000 --publish 127.0.0.1:8080:8080");
  expect(preview).not.toMatch(/privileged|do-not-run/);
  click("Cancel");
  expect(invoke).toHaveBeenCalledTimes(1);
});

it("rejects ambiguous port mappings and nonliteral image references", async () => {
  render(<Environments active repository="/example" />);
  enter("Local image", "node:22");
  for (const ports of ["0.0.0.0:8888", "22", "8080,8080", "65536"]) {
    enter("Container ports", ports);
    expect(screen.getByRole("button", { name: "Mount project" })).toHaveProperty("disabled", true);
  }
  fireEvent.click(screen.getByText("Import devcontainer.json"));
  invoke.mockResolvedValueOnce({ truncated: false, text: JSON.stringify({ image: "--entrypoint" }) });
  click("Read configuration");
  expect(await screen.findByText(/requires a literal image name/)).toBeTruthy();
  expect(screen.queryByText("Use settings")).toBeNull();
  expect(invoke).toHaveBeenCalledTimes(1);
});
