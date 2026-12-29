import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Browser } from "../src/components/workbench/Browser.js";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
const first = { url: "http://localhost:3000/", back: false, forward: false, error: "", loading: false };
const second = { ...first, url: "http://localhost:3000/app", back: true };
const tick = (ms = 0) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });
const input = () => screen.getByRole<HTMLInputElement>("textbox", { name: "Page address" });
const button = (name: string) => screen.getByRole("button", { name });
const request = () => invoke.mock.lastCall?.[1].request;

beforeEach(() => {
  vi.useFakeTimers();
  vi.stubGlobal("__TAURI_INTERNALS__", {});
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
  vi.spyOn(window.navigator, "platform", "get").mockReturnValue("MacIntel");
  window.__CODY_WORKBENCH_PAGE__ = "local-page";
  invoke.mockResolvedValue(first);
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  invoke.mockReset();
  delete window.__CODY_WORKBENCH_PAGE__;
});

it("loads in a private view, follows link navigation and respects an unfinished address", async () => {
  const inspect = vi.fn();
  const { unmount } = render(<Browser initialAddress={first.url} onInspect={inspect}/>);
  await tick();
  expect(screen.queryByTitle("Page preview")).toBeNull();
  expect(invoke).toHaveBeenCalledWith("browser_preview", { pageKey: "local-page",
    request: expect.objectContaining({ action: "open", url: first.url }) });
  const owner = request().owner;
  invoke.mockResolvedValue(second);
  await tick(320);
  expect(input().value).toBe(second.url);
  fireEvent.change(input(), { target: { value: "other.test" } });
  fireEvent.click(button("Ask agent"));
  expect(inspect).toHaveBeenCalledWith(second.url);
  invoke.mockResolvedValue({ ...first, forward: true });
  fireEvent.click(button("Back"));
  await tick();
  expect(request().action).toBe("back");
  expect(input().value).toBe("other.test");
  fireEvent.keyDown(input(), { key: "Escape" });
  expect(input().value).toBe(first.url);
  expect(button("Forward").hasAttribute("disabled")).toBe(false);
  unmount();
  await tick();
  expect(request()).toMatchObject({ action: "close", owner });
});

it("reports failed loads, retries a repeated URL, and reuses a detached panel", async () => {
  invoke.mockResolvedValue({ ...first, error: "Cannot reach this server" });
  render(<Browser initialAddress={first.url} onInspect={vi.fn()}/>);
  await tick();
  expect(screen.getByRole("alert").textContent).toContain("Cannot reach");
  expect(button("Ask agent").hasAttribute("disabled")).toBe(true);
  invoke.mockResolvedValue(first);
  fireEvent.click(button("Try again"));
  await tick();
  expect(request().action).toBe("reload");
  expect(screen.queryByRole("alert")).toBeNull();
  fireEvent.click(button("Go"));
  await tick();
  expect(button("Ask agent").hasAttribute("disabled")).toBe(false);
  invoke.mockResolvedValue(second);
  fireEvent(window, new CustomEvent("cody-browser-open", { detail: second.url }));
  await tick();
  expect(request()).toMatchObject({ action: "open", url: second.url });
  expect(input().value).toBe(second.url);
});
