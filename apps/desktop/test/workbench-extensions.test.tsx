import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import { useState } from "react";
import { Workbench } from "../src/components/workbench/Workbench.js";
import { example, expandCommand, extensionCommands, parseExtension, saveExtensions } from "../src/components/workbench/extensionLibrary.js";
import type { Pane } from "../src/components/workbench/preferences.js";
import { Composer } from "../src/components/Composer.js";
import { createHostCall, type HostBindings } from "../src/agui/hostTools.js";
import { requestTerminal, shareTerminal, type TerminalPrompt } from "../src/components/workbench/sharedTerminal.js";

beforeEach(() => localStorage.clear());
const installed = { extension: example, enabled: true };
const library = { installed: [installed], theme: "review" };
const run = vi.fn();
function Desktop({ repository = "/tmp/a" }: { repository?: string }) {
  const [pane, setPane] = useState<Pane | null>("mods");
  return <Workbench pane={pane} onChange={setPane} repository={repository} onCommand={run}
    onInspect={vi.fn()} onPlugins={vi.fn()}><main>Chat</main></Workbench>;
}
const click = async (name: string | RegExp) => fireEvent.click(await screen.findByRole("button", { name }));

it("installs a panel, applies a theme, remembers per-repository checks and removes it", async () => {
  const desktop = render(<Desktop />);
  await click("Review desk example");
  await click("Install extension");
  fireEvent.change(screen.getByLabelText("Theme"), { target: { value: "review" } });
  expect(document.querySelector(".wb-root")?.getAttribute("style")).toContain("#155f86");
  await click("Review desk");
  fireEvent.click(screen.getByLabelText("Check the changed files"));
  await click(/Draft a review/);
  expect(run).toHaveBeenCalledWith("/review:check");
  desktop.rerender(<Desktop repository="/tmp/b" />);
  expect((screen.getByLabelText("Check the changed files") as HTMLInputElement).checked).toBe(false);
  desktop.unmount();
  render(<Desktop />);
  await click("Review desk");
  expect((screen.getByLabelText("Check the changed files") as HTMLInputElement).checked).toBe(true);
  await click("Mods");
  await click("Uninstall");
  expect(screen.queryByRole("button", { name: "Review desk" })).toBeNull();
  expect(document.querySelector(".wb-root")?.getAttribute("style") ?? "").not.toContain("155f86");
});

it("rejects executable fields, arbitrary colours, invalid targets and overlapping shortcuts", () => {
  for (const patch of [{ script: "run" }, { theme: { light: "url(x)", dark: "#123456" } },
    { commands: [{ name: "cmd", title: "Run", pane: "invoke" }] }, { panel: null }]) {
    expect(() => parseExtension(JSON.stringify({ ...example, ...patch }))).toThrow();
  }
  expect(() => saveExtensions({ installed: [installed, { enabled: true, extension: { ...example, id: "duplicate" } }], theme: null })).toThrow(/already in use/);
  expect(extensionCommands({ installed: [{ ...installed, enabled: false }], theme: null })).toEqual([]);
});

it("expands slash commands before sending or queueing", async () => {
  const send = vi.fn(), queue = vi.fn(), command = vi.fn();
  const commands = extensionCommands(library);
  render(<Composer isRunning canQueue onSend={send} onQueue={queue} onExtension={command} extensionCommands={commands} />);
  const field = screen.getByRole("textbox");
  fireEvent.change(field, { target: { value: "/review:check src/$&.rs" } });
  fireEvent.keyDown(field, { key: "Enter" });
  expect(command).toHaveBeenCalledWith("/review:check", "src/$&.rs");
  expect(expandCommand(commands[1], "src/$&.rs")).toContain("src/$&.rs");
  expect(() => expandCommand({ ...commands[1], prompt: "$ARGUMENTS".repeat(100) }, "x".repeat(1000))).toThrow(/64K/);
  expect(send).not.toHaveBeenCalled();
  expect(queue).not.toHaveBeenCalled();
});

it("routes explicit shared-terminal calls only after per-command confirmation and cancels on expiry", async () => {
  const send = vi.fn(async () => {});
  let pending: TerminalPrompt | null = null;
  const sharing = shareTerminal("repo", send, prompt => { pending = prompt; });
  const abort = new AbortController();
  const host = createHostCall(() => ({ terminal: (args, signal) => requestTerminal("repo", args, signal) }) as HostBindings, abort.signal);
  try {
    const result = host("desktop.terminal", { action: "run", command: "pwd" });
    expect(send).not.toHaveBeenCalled();
    await waitFor(() => expect(pending?.command).toBe("pwd"));
    pending!.decide(true);
    await result;
    expect(send).toHaveBeenCalledWith("pwd\r");
    sharing.record(new TextEncoder().encode("ok"));
    expect(await host("desktop.terminal", { action: "read" })).toEqual({ output: "ok", submitted: false });
    const interrupt = host("desktop.terminal", { action: "interrupt" });
    abort.abort();
    await expect(interrupt).rejects.toThrow(/declined|expired/);
    await expect(host("desktop.terminal", { action: "read", command: "pwd" })).rejects.toThrow(/command/);
    expect(send).toHaveBeenCalledTimes(1);
  } finally { sharing.revoke(); }
});

it("opens every workbench pane from the app and dispatches keyboard shortcuts once", async () => {
  const { App } = await import("../src/App.js");
  saveExtensions(library);
  render(<App />);
  for (const name of ["Files", "Changes", "Browser", "Agents", "Mods", "Review desk"]) {
    await click(name);
    expect(screen.getByRole("complementary", { name: name + " panel" })).toBeTruthy();
  }
  fireEvent.keyDown(window, { ctrlKey: true, code: "Backquote", key: "`" });
  expect(screen.getByRole("complementary", { name: "Terminal panel" })).toBeTruthy();
  fireEvent.keyDown(window, { ctrlKey: true, code: "Backslash", key: "\\" });
  expect(screen.queryByRole("complementary", { name: "Terminal panel" })).toBeNull();
  fireEvent.keyDown(window, { ctrlKey: true, shiftKey: true, code: "KeyD", key: "D" });
  expect(screen.getByRole("complementary", { name: "Changes panel" })).toBeTruthy();
  fireEvent.keyDown(window, { ctrlKey: true, shiftKey: true, code: "KeyR", key: "R" });
  fireEvent.keyDown(window, { ctrlKey: true, shiftKey: true, code: "KeyR", key: "R", repeat: true });
  const draft = screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Objective" });
  expect(draft.value).toBe(expandCommand(extensionCommands(library)[1], ""));
}, 15000);
