import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Environments } from "../src/components/workbench/Environments.js";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke, Channel: class {} }));
const enter = (label: string, value: string) => fireEvent.change(screen.getByLabelText(label), { target: { value } });
const click = (name: string) => fireEvent.click(screen.getByRole("button", { name }));

beforeEach(() => {
  window.__CODY_WORKBENCH_PAGE__ = "trusted";
  invoke.mockReset();
});
afterEach(() => {
  delete window.__CODY_WORKBENCH_PAGE__;
  vi.useRealTimers();
});

it("requires a matching command preview before reading pods or logs", async () => {
  const command = ["kubectl", "--context", "dev", "--namespace", "test", "get", "pods"];
  invoke.mockResolvedValueOnce({ command }).mockResolvedValueOnce({ command, stdout: "web-1\tRunning\tnode3\tfixture\n", stderr: "" })
    .mockResolvedValueOnce({ command: ["kubectl","logs","web-1"] });
  render(<Environments active repository="/example" />);
  click("Kubernetes");
  expect(invoke).not.toHaveBeenCalled();
  expect(screen.getByRole("button", { name: "Pods" })).toHaveProperty("disabled", true);
  enter("CLI context", "dev");
  enter("Namespace", "test");
  click("Pods");
  await screen.findByText(command.join(" "));
  expect(invoke).toHaveBeenCalledTimes(1);
  expect(invoke).toHaveBeenCalledWith("inspect_resources", { repository: "/example", pageKey: "trusted", confirmed: null,
    request: { engine: "kubernetes", action: "pods", target: "", context: "dev", namespace: "test" } });
  click("Run once");
  const grid = within(await screen.findByRole("table"));
  expect(grid.getByText("Running")).toBeTruthy();
  expect(invoke.mock.calls[1][1].confirmed).toEqual(command);
  click("web-1");
  click("Logs");
  await screen.findByText("kubectl logs web-1");
  click("Cancel");
  expect(invoke.mock.calls[2][1].request.target).toBe("web-1");
  expect(invoke).toHaveBeenCalledTimes(3);
  enter("Namespace", "next");
  expect(screen.queryByRole("table")).toBeNull();
});

it("refreshes only the confirmed inspection and stops when hidden", async () => {
  vi.useFakeTimers();
  const output = { command: ["docker", "stats"], stdout: "worker\t2%\t31MB\t0\n", stderr: "" };
  invoke.mockResolvedValue(output);
  const panel = render(<Environments active repository="/example" />);
  click("Docker inventory");
  enter("CLI context", "default");
  await act(async () => { click("Usage"); });
  await act(async () => { click("Refresh every 15s"); });
  expect(screen.getByText("31MB")).toBeTruthy();
  await act(async () => { await vi.advanceTimersByTimeAsync(15000); });
  expect(invoke).toHaveBeenCalledTimes(3);
  expect(invoke.mock.calls[1]).toEqual(invoke.mock.calls[2]);
  panel.rerender(<Environments active={false} repository="/example" />);
  await act(async () => { await vi.advanceTimersByTimeAsync(30000); });
  expect(invoke).toHaveBeenCalledTimes(3);
});

it("labels previous results on failure and clears them on a checkout switch", async () => {
  const output = { command: ["docker","context","ls"], stdout: "dev\n", stderr: "" };
  invoke.mockResolvedValueOnce(output).mockResolvedValueOnce(output).mockRejectedValueOnce("CLI missing");
  const panel = render(<Environments active repository="/example" />);
  click("Docker inventory");
  click("Contexts");
  fireEvent.click(await screen.findByText("Run once"));
  await screen.findByText("dev");
  click("Contexts");
  expect((await screen.findByRole("alert")).textContent).toContain("CLI missing");
  expect(screen.getByText(/Previous result/)).toBeTruthy();
  panel.rerender(<Environments active repository="/next" />);
  expect(screen.queryByText("dev")).toBeNull();
});
