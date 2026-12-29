import { fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { Marketplace } from "../src/components/workbench/Marketplace.js";
import { catalog } from "../src/components/workbench/marketCatalog.js";
import { extensionCommands, saveExtensions, type Library } from "../src/components/workbench/extensionLibrary.js";

const market = <Marketplace active repository={null}/>;
const installed = (): Library => JSON.parse(localStorage.getItem("codypendent.mods.v1")!);
const card = (name: string) => within(screen.getByRole("article", { name }));
const click = (title: string, label: string) => fireEvent.click(card(title).getByRole("button", { name: label }));
afterEach(() => { vi.restoreAllMocks(); localStorage.clear(); });

it("searches offline by slash command, installs a panel and manages its commands", () => {
  const fetch = vi.spyOn(globalThis, "fetch");
  const view = render(market);
  expect(screen.getAllByRole("article")).toHaveLength(catalog.length);
  fireEvent.change(screen.getByLabelText("Search extensions"), { target: { value: "/api:client" } });
  expect(screen.getAllByRole("article")).toHaveLength(1);
  click("API contracts", "Install");
  expect(extensionCommands(installed()).map(x => x.slash)).toEqual(["/api:contract", "/api:client"]);
  expect(installed().installed[0].extension.panel?.checklist).toHaveLength(3);
  click("API contracts", "Disable");
  expect(extensionCommands(installed())).toEqual([]);
  view.unmount();
  render(market);
  fireEvent.click(screen.getByText("Installed"));
  click("API contracts", "Enable");
  expect(extensionCommands(installed())).toHaveLength(2);
  click("API contracts", "Uninstall");
  expect(installed().installed).toEqual([]);
  expect(screen.getByRole("status")).toBeTruthy();
  expect(fetch).not.toHaveBeenCalled();
});

it("changes the active theme only when requested and restores defaults on disable", () => {
  render(market);
  fireEvent.click(screen.getByText("Themes"));
  expect(screen.getAllByRole("article")).toHaveLength(2);
  click("Kelp", "Install");
  expect(installed().theme).toBeNull();
  click("Kelp", "Apply theme");
  expect(installed().theme).toBe("kelp");
  click("Kelp", "Disable");
  expect(installed().theme).toBeNull();
});

it("preserves custom extensions with conflicting IDs", () => {
  const custom = { ...catalog[0], description: "Local version" };
  saveExtensions({ installed: [{ extension: custom, enabled: true }], theme: null });
  render(market);
  expect(card(custom.title).getByText(/local extension uses this ID/)).toBeTruthy();
  expect(card(custom.title).queryByRole("button")).toBeNull();
  expect(installed().installed[0].extension).toEqual(custom);
});
