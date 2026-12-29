import { useState } from "react";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { App } from "../src/App.js";
import { AppIconProvider, AppIconSetting } from "../src/components/AppIcon.js";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  invoke.mockReset();
  delete window.__CODY_WORKBENCH_PAGE__;
  delete document.documentElement.dataset.theme;
  localStorage.clear();
  document.querySelector("link[data-test-icon]")?.remove();
});

function Settings() {
  const [open, setOpen] = useState(false);
  return <AppIconProvider open={open} setOpen={setOpen}><AppIconSetting /></AppIconProvider>;
}

const choose = (name: string) => fireEvent.click(screen.getByRole("radio", { name }));
const setting = () => screen.getByRole("button", { name: /^App icon/ });

it("defaults to Midnight, ignores unknown keys and restores the default from the palette", () => {
  localStorage.setItem("codypendent.appIcon", "constructor");
  localStorage.setItem("codypendent.appearance", "light");
  render(<App />);
  fireEvent.keyDown(window, { key: "k", metaKey: true });
  const filter = screen.getByLabelText("Command palette filter");
  fireEvent.change(filter, { target: { value: "Choose app icon" } });
  fireEvent.keyDown(filter, { key: "Enter" });
  expect(screen.getAllByRole("radio")).toHaveLength(9);
  expect(screen.getByRole<HTMLInputElement>("radio", { name: "Midnight" }).checked).toBe(true);
  choose("Fold");
  expect(localStorage.getItem("codypendent.appIcon")).toBe("fold");
  fireEvent.click(screen.getByRole("button", { name: "Restore Midnight" }));
  expect(localStorage.getItem("codypendent.appIcon")).toBe("midnight");
  fireEvent.keyDown(document.activeElement!, { key: "Escape" });
  expect(screen.queryByRole("dialog", { name: "App icon" })).toBeNull();
  expect(screen.getByLabelText<HTMLSelectElement>("Appearance").value).toBe("light");
});

it("updates the setting, assistant and favicon even if the choice cannot be saved", () => {
  const link = document.createElement("link");
  link.rel = "icon";
  link.href = "/original.png";
  link.dataset.testIcon = "";
  document.head.append(link);
  vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => { throw Error("disabled"); } });
  const app = render(<Settings />);
  fireEvent.click(setting());
  choose("Mint");
  expect(screen.getByRole("status").textContent).toContain("until you close");
  expect(setting().querySelector("img")?.getAttribute("src")).toBe("/icons/mint.png");
  expect(link.getAttribute("href")).toBe("/icons/mint.png");
  expect(document.documentElement.style.getPropertyValue("--cody-app-icon")).toContain("/icons/mint.png");
  expect(invoke).not.toHaveBeenCalled();
  app.unmount();
  expect(link.getAttribute("href")).toBe("/original.png");
  expect(document.documentElement.style.getPropertyValue("--cody-app-icon")).toBe("");
});

it("waits for the native page, then retries a failed Dock update with the saved choice", async () => {
  vi.stubGlobal("__TAURI_INTERNALS__", {});
  invoke.mockRejectedValueOnce(Error("Dock unavailable")).mockResolvedValue(undefined);
  localStorage.setItem("codypendent.appIcon", "rose");
  render(<Settings />);
  fireEvent.click(setting());
  expect(invoke).not.toHaveBeenCalled();
  window.__CODY_WORKBENCH_PAGE__ = "fixture";
  fireEvent(window, new Event("cody-workbench-ready"));
  expect((await screen.findByRole("alert")).textContent).toContain("Dock");
  fireEvent.click(screen.getByRole("button", { name: "Retry" }));
  await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
  expect(invoke).toHaveBeenCalledTimes(2);
  expect(invoke).toHaveBeenLastCalledWith("set_app_icon", { icon: "rose", pageKey: "fixture" });
});

it("applies the latest choice after a slow native update", async () => {
  vi.stubGlobal("__TAURI_INTERNALS__", {});
  window.__CODY_WORKBENCH_PAGE__ = "fixture";
  let finish!: () => void;
  invoke.mockReturnValueOnce(new Promise<void>(resolve => { finish = resolve; }));
  render(<Settings />);
  await waitFor(() => expect(invoke).toHaveBeenCalledTimes(1));
  fireEvent.click(setting());
  choose("Petrol");
  choose("Cobalt");
  expect(localStorage.getItem("codypendent.appIcon")).toBe("cobalt");
  expect(invoke).toHaveBeenCalledTimes(1);
  await act(async () => { finish(); });
  expect(invoke.mock.calls.map(([, args]) => args.icon)).toEqual(["midnight", "cobalt"]);
});
