import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { Extensions } from "../src/components/workbench/Extensions.js";
import { Marketplace } from "../src/components/workbench/Marketplace.js";
import { example, saveExtensions, type Library } from "../src/components/workbench/extensionLibrary.js";

const storage = "codypendent.mods.v1";
const saved = (): Library => JSON.parse(localStorage.getItem(storage)!);
const click = (name: string) => fireEvent.click(screen.getByRole("button", { name }));
const change = (label: string, value: string) => fireEvent.change(screen.getByLabelText(label), { target: { value } });
const library = (enabled = true): Library => ({ installed: [{ extension: example, enabled }], theme: null });

afterEach(() => { localStorage.clear(); vi.restoreAllMocks(); });

it("builds a local command, panel and theme with an inert preview and a JSON round trip", () => {
  const fetch = vi.spyOn(globalThis, "fetch");
  render(<Extensions/>);
  click("Build extension");
  change("Extension name", "Code review");
  change("Extension ID", "audit");
  change("Prompt template", "Inspect $ARGUMENTS");
  change("Sample arguments", "src/$&.ts");
  expect(screen.getByText("Inspect src/$&.ts")).toBeTruthy();
  click("Add command");
  change("Command ID", "tests");
  change("Tool", "tests");
  click("Move command up");
  fireEvent.click(screen.getByLabelText("Add panel"));
  change("Checklist", "Read diff\nRun tests");
  fireEvent.click(screen.getByLabelText("Add theme"));
  change("Light accent", "#aabbcc");
  click("JSON");
  const textarea = screen.getByLabelText<HTMLTextAreaElement>("Extension JSON");
  expect(JSON.parse(textarea.value).panel.checklist).toEqual(["Read diff", "Run tests"]);
  click("Select JSON to copy");
  expect(textarea.selectionEnd).toBe(textarea.value.length);
  click("Visual editor");
  expect(localStorage.getItem(storage)).toBeNull();
  click("Install extension");
  const mod = saved().installed[0].extension;
  expect(mod.commands.map(c => c.name)).toEqual(["tests", "review"]);
  expect(mod.commands[0].pane).toBe("tests");
  expect(mod.theme?.light).toBe("#aabbcc");
  expect(JSON.stringify(saved())).not.toContain("src/$&.ts");
  expect(fetch).not.toHaveBeenCalled();
});

it("preserves disabled state when customising and duplicates with fresh command IDs and no shortcut conflicts", () => {
  saveExtensions(library(false));
  render(<Extensions/>);
  click("Customise");
  change("Description", "My personal workflow");
  click("Replace extension");
  expect(saved().installed[0].enabled).toBe(false);
  expect(saved().installed[0].extension.description).toBe("My personal workflow");
  click("Duplicate");
  click("Install extension");
  const [original, copied] = saved().installed;
  expect(copied.extension.id).not.toBe(original.extension.id);
  expect(copied.extension.panel?.title).not.toBe(original.extension.panel?.title);
  expect(copied.extension.commands.every(cmd => !cmd.shortcut)).toBe(true);
  expect(original.extension.commands[0].shortcut).toBeTruthy();
});

it("lists custom extensions in Installed and synchronises changes from other windows", () => {
  const remote = library();
  saveExtensions(remote);
  render(<Marketplace active repository={null}/>);
  click("Installed");
  const card = within(screen.getByRole("article", { name: example.title }));
  expect(card.getByText("Local")).toBeTruthy();
  fireEvent.click(card.getByRole("button", { name: "Disable" }));
  expect(saved().installed[0].enabled).toBe(false);
  act(() => {
    localStorage.setItem(storage, JSON.stringify(remote));
    window.dispatchEvent(new StorageEvent("storage", { key: storage }));
  });
  expect(card.getByRole("button", { name: "Disable" })).toBeTruthy();
});

it("prevents stale replacements after another window saves the same extension", () => {
  saveExtensions(library());
  render(<Extensions/>);
  click("Customise");
  change("Description", "My draft");
  const updated = library();
  updated.installed[0] = { enabled: true, extension: { ...example, description: "Remote version" } };
  act(() => {
    localStorage.setItem(storage, JSON.stringify(updated));
    window.dispatchEvent(new StorageEvent("storage", { key: storage }));
  });
  click("Replace extension");
  expect(screen.getByRole("alert").textContent).toContain("changed while editing");
  expect(saved().installed[0].extension.description).toBe("Remote version");
  expect(screen.getByLabelText<HTMLTextAreaElement>("Description").value).toBe("My draft");
});

it("keeps executable manifests out of the builder and reports conflicts without overwriting bindings", () => {
  localStorage.setItem("codypendent.keymap.v1", JSON.stringify({ "pane:files": "Ctrl+Shift+H" }));
  render(<Extensions/>);
  click("Add extension");
  change("Extension JSON", JSON.stringify({ ...example, script: "run()" }));
  expect(screen.getByRole<HTMLButtonElement>("button", { name: "Visual editor" }).disabled).toBe(true);
  expect(screen.getByRole<HTMLButtonElement>("button", { name: "Install extension" }).disabled).toBe(true);
  change("Extension JSON", JSON.stringify(example));
  click("Visual editor");
  change("Shortcut", "Ctrl+Shift+H");
  click("Install extension");
  expect(screen.getByRole("alert").textContent).toContain("already assigned");
  expect(localStorage.getItem(storage)).toBeNull();
});

it("keeps conflicting shortcuts disabled when an extension is enabled from Installed", () => {
  saveExtensions(library(false));
  localStorage.setItem("codypendent.keymap.v1", JSON.stringify({ "pane:files": "Ctrl+Shift+D" }));
  render(<Marketplace active repository={null}/>);
  click("Installed");
  click("Enable");
  expect(screen.getByRole("alert").textContent).toContain("Ctrl+Shift+D");
  expect(saved().installed[0].enabled).toBe(false);
});
