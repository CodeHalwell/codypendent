import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Browser } from "../src/components/workbench/Browser.js";
import { LiveBrowser } from "../src/components/workbench/LiveBrowser.js";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
const start = {
  id: "inspect-1", url: "http://localhost:3000/", stage: "Starting browser", control: "agent",
  width: 1080, height: 720, step: 0, total: 0,
};
const ready = { ...start, image: "/9j/AA==" };
const browser = (sessionId: string | null) => <LiveBrowser sessionId={sessionId} active>
  <input aria-label="Manual preview" />
</LiveBrowser>;
const tick = (ms = 0) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });

beforeEach(() => {
  vi.useFakeTimers();
  window.__CODY_WORKBENCH_PAGE__ = "page";
  invoke.mockResolvedValue(null);
});
afterEach(() => {
  invoke.mockReset();
  vi.useRealTimers();
  delete window.__CODY_WORKBENCH_PAGE__;
});

it("retains the manual page when attaching a session and drops the previous session's image immediately", async () => {
  const { rerender } = render(browser(null));
  const input = screen.getByRole<HTMLInputElement>("textbox");
  fireEvent.change(input, { target: { value: "localhost:3000" } });
  invoke.mockResolvedValueOnce(ready);
  rerender(browser("first"));
  await tick();
  expect(screen.getByRole("img")).toBeTruthy();
  expect(screen.queryByRole("textbox")).toBeNull();
  rerender(browser("second"));
  expect(screen.queryByRole("img")).toBeNull();
  expect(screen.getByRole("textbox")).toBe(input);
  expect(input.value).toBe("localhost:3000");
});

it("returns to the manual preview if an inspection ends before the first image", async () => {
  invoke.mockResolvedValueOnce(start);
  render(browser("first"));
  await tick();
  expect(screen.getByText(/Waiting for the first frame/)).toBeTruthy();
  await tick(300);
  expect(screen.queryByText("Last frame")).toBeNull();
  expect(screen.getByRole("textbox")).toBeTruthy();
});

it("keeps a real last frame available until dismissed", async () => {
  invoke.mockResolvedValueOnce(ready);
  render(browser("first"));
  await tick(300);
  expect(screen.getByText("Last frame")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Back to preview" }));
  expect(screen.getByRole("textbox")).toBeTruthy();
});

it("surfaces repeated failures without obstructing previews or flashing on a transient failure", async () => {
  invoke.mockRejectedValueOnce("Busy").mockResolvedValueOnce(null).mockRejectedValue("Connection lost");
  render(browser("first"));
  await tick(900);
  expect(screen.queryByRole("status")).toBeNull();
  await tick(300);
  expect(screen.getByRole("status").textContent).toContain("Connection lost");
  expect(screen.getByRole("textbox")).toBeTruthy();
  invoke.mockResolvedValue(null);
  await tick(300);
  expect(screen.queryByRole("status")).toBeNull();
});

it("keeps the manual address and previous navigation entry when a chat connects", async () => {
  const view = render(<Browser onInspect={vi.fn()} />);
  const input = screen.getByLabelText<HTMLInputElement>("Page address");
  for (const value of ["localhost:3000", "localhost:5173"]) {
    fireEvent.change(input, { target: { value } });
    fireEvent.click(screen.getByRole("button", { name: "Go" }));
  }
  view.rerender(<Browser onInspect={vi.fn()} sessionId="attached" />);
  await tick();
  expect(screen.getByLabelText("Page address")).toBe(input);
  expect(input.value).toBe("http://localhost:5173/");
  fireEvent.click(screen.getByRole("button", { name: "Back" }));
  expect(input.value).toBe("http://localhost:3000/");
});
