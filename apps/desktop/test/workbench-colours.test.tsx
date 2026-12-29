import { readFileSync } from "node:fs";
import { join } from "node:path";
import { fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Extensions } from "../src/components/workbench/Extensions.js";
import { parseExtension } from "../src/components/workbench/extensionLibrary.js";
import { catalog } from "../src/components/workbench/marketCatalog.js";
import { mapGutters, observeMapTheme } from "../src/components/workbench/language/stickyScopes.js";

const style = document.createElement("style");
style.textContent = readFileSync(join(__dirname, "../src/theme.css"), "utf8");
const root = document.documentElement;
beforeEach(() => { document.head.append(style); });
afterEach(() => {
  style.remove();
  delete root.dataset.theme;
  vi.unstubAllGlobals();
});

it.each(["light", "dark"])("keeps both extension palettes editable and exportable in %s mode", mode => {
  root.dataset.theme = mode;
  render(<Extensions/>);
  fireEvent.click(screen.getByRole("button", { name: "Build extension" }));
  fireEvent.click(screen.getByLabelText("Add theme"));
  fireEvent.click(screen.getByLabelText("Custom background"));
  const input = (label: string) => screen.getByLabelText<HTMLInputElement>(label);
  expect(input("Light accent").value).toBe("#155f86");
  expect(input("Dark accent").value).toBe("#86d5ff");
  expect(input("Light background").value).toBe("#fafafa");
  expect(input("Dark background").value).toBe("#14191f");
  fireEvent.change(input("Dark background"), { target: { value: "#001122" } });
  expect(screen.getByText("Dark theme").style.backgroundColor).toBe("rgb(0, 17, 34)");
  fireEvent.click(screen.getByRole("button", { name: "JSON" }));
  const text = screen.getByLabelText<HTMLTextAreaElement>("Extension JSON").value;
  expect(parseExtension(text).theme).toEqual({ light: "#155f86", dark: "#86d5ff", canvas: ["#fafafa", "#001122"] });
});

it("ships the original concrete palette pairs in the offline extension manifests", () => {
  const theme = (id: string) => catalog.find(bundle => bundle.id === id)?.theme;
  expect(theme("kelp")).toEqual({ light: "#087162", dark: "#74e4c8", canvas: ["#f4fbf8", "#102422"] });
  expect(theme("mulberry")).toEqual({ light: "#953564", dark: "#ffa4d3", canvas: ["#fff8fb", "#231622"] });
});

it("redraws minimap markers with concrete canvas colours until the editor closes", async () => {
  const system = new EventTarget();
  vi.stubGlobal("matchMedia", () => system);
  const markers = vi.fn(() => mapGutters(new Map([[0, 1], [1, 2], [2, 3]]), new Set([3])));
  const stop = observeMapTheme(markers);
  root.dataset.theme = "dark";
  await Promise.resolve();
  expect(markers).toHaveLastReturnedWith([{ 1: "#ff7b72", 2: "#e3b341", 3: "#39c5cf" }, { 4: "#d2a8ff" }]);
  root.dataset.theme = "light";
  await Promise.resolve();
  expect(markers).toHaveLastReturnedWith([{ 1: "#cf222e", 2: "#7d4e00", 3: "#1b7c83" }, { 4: "#6639ba" }]);
  system.dispatchEvent(new Event("change"));
  expect(markers).toHaveBeenCalledTimes(3);
  stop();
  delete root.dataset.theme;
  system.dispatchEvent(new Event("change"));
  await Promise.resolve();
  expect(markers).toHaveBeenCalledTimes(3);
});
