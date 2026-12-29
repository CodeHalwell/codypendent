import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Layouts } from "../src/components/workbench/Layouts.js";
import { PopOut, usePanelActions } from "../src/components/workbench/PanelWindows.js";
import { defaults, type Mod } from "../src/components/workbench/preferences.js";
import { Updates, sameBuild } from "../src/components/workbench/Updates.js";
import { VisualReview, type ElementBox } from "../src/components/workbench/VisualReview.js";

const { invoke, openFile } = vi.hoisted(() => ({ invoke: vi.fn(), openFile: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("../src/components/workbench/openFile.js", () => ({ openFile }));
const pageKey = "test-page", repository = "/fixture", sessionId = "test-session";
const button = (name: string) => screen.getByRole<HTMLButtonElement>("button", { name });
const click = (name: string) => fireEvent.click(button(name));
const calls = (command: string) => invoke.mock.calls.filter(([method]) => method === command).map(([, args]) => args);

beforeEach(() => {
  window.__CODY_WORKBENCH_PAGE__ = pageKey;
  localStorage.clear();
});
afterEach(() => {
  delete window.__CODY_WORKBENCH_PAGE__;
  localStorage.clear();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  invoke.mockReset();
  openFile.mockReset();
});

const page = "http://127.0.0.1:5173/settings";
const url = page + "?private=value#fragment";
const token = "baseline-0123456789abcdef";
const box: ElementBox = {
  selector: "#save", label: "Save settings", tag: "button", rect: [120, 80, 40, 20],
  source: "", className: "primary", display: "block", color: "blue", font: "14px",
};
const sizes = ["desktop", "tablet", "phone"];

async function selectButton(attach: () => Promise<string>) {
  const onAsk = vi.fn(), onOpenFile = vi.fn();
  let count = 0;
  invoke.mockImplementation(async (command, { viewport }) => {
    if (command === "capture_preview") return {
      width: 400, height: 800, image: viewport + ++count, truncated: false,
      boxes: [{ ...box, selector: "main", rect: [0, 0, 400, 800] }, box],
    };
    if (command === "workspace_search") return { files: [{ path: "Settings.tsx", hits: [{ line: 8 }] }] };
    if (command === "attach_baseline") return attach();
    throw Error("Unexpected call " + command);
  });
  const props = { url, repository, sessionId, onAsk, onOpenFile, close: vi.fn() };
  const { rerender } = render(<VisualReview {...props}/>);
  click("Capture baseline");
  await waitFor(() => expect(button("phone").disabled).toBe(false));
  click("phone");
  const shot = screen.getByAltText("Before site preview");
  vi.spyOn(shot, "getBoundingClientRect").mockReturnValue(new DOMRect(20, 10, 200, 400));
  fireEvent.click(shot, { clientX: 90, clientY: 55 });
  fireEvent.click(await screen.findByText("Settings.tsx:8"));
  expect(onOpenFile).toHaveBeenCalledWith("Settings.tsx", 8);
  fireEvent.change(screen.getByLabelText("Requested visual change"), { target: { value: "Align this button" } });
  return { props, rerender };
}

it("attaches the selected phone baseline to this chat and compares all three sizes once after the run", async () => {
  const { props, rerender } = await selectButton(async () => token);
  expect(calls("capture_preview")).toEqual(sizes.map(viewport => ({ pageKey, url, viewport })));
  click("Add fix to draft");
  await waitFor(() => expect(props.onAsk).toHaveBeenCalledTimes(1));
  expect(calls("attach_baseline")).toEqual([{ pageKey, sessionId, url: page, image: "phone3" }]);
  const prompt = props.onAsk.mock.calls[0][0] as string;
  expect(prompt).toContain(JSON.stringify({ url: page, baseline: token, screenshot: true }));
  expect(prompt).not.toMatch(/private=value|fragment|phone3/);
  expect(JSON.parse(prompt.split("\n").at(-1)!)).toEqual({
    page, viewport: "phone", element: box, possibleSources: [{ path: "Settings.tsx", line: 8 }],
  });
  rerender(<VisualReview {...props} running runId="run-1"/>);
  expect(calls("capture_preview")).toHaveLength(3);
  rerender(<VisualReview {...props} runId={null}/>);
  expect((await screen.findByAltText("After site preview")).getAttribute("src")).toContain("phone6");
  expect(calls("capture_preview").map(args => args.viewport)).toEqual([...sizes, ...sizes]);
  rerender(<VisualReview {...props} running runId="run-2"/>);
  rerender(<VisualReview {...props} runId={null}/>);
  expect(calls("capture_preview")).toHaveLength(6);
  click("New baseline");
  await waitFor(() => expect(calls("capture_preview")).toHaveLength(9));
  expect(screen.queryByAltText("After site preview")).toBeNull();
  expect(screen.queryByLabelText("Requested visual change")).toBeNull();
});

it("keeps baseline failures visible and lets the user send without attaching a screenshot", async () => {
  const { props } = await selectButton(async () => { throw Error("Attachment expired"); });
  click("Add fix to draft");
  expect((await screen.findByRole("alert")).textContent).toContain("Attachment expired");
  expect(props.onAsk).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("checkbox", { name: /Attach this screenshot/ }));
  click("Add fix to draft");
  expect(calls("attach_baseline")).toHaveLength(1);
  expect(props.onAsk).toHaveBeenCalledTimes(1);
  expect(props.onAsk.mock.calls[0][0]).not.toContain('"baseline"');
});

it("drops a late baseline token when the user switches sessions", async () => {
  let resolve!: (value: string) => void;
  const pending = new Promise<string>(complete => { resolve = complete; });
  const { props, rerender } = await selectButton(() => pending);
  click("Add fix to draft");
  expect(button("Add fix to draft").disabled).toBe(true);
  rerender(<VisualReview {...props} sessionId="another-session"/>);
  await act(async () => { resolve(token); await pending; });
  expect(props.onAsk).not.toHaveBeenCalled();
});

const status = { version: "0.14.0", build: "0.14.0+abcdef1-dirty", running: "local-app", installed: "local-app",
  supported: true, previous: "backup", location: "/fixture/Codypendent.app" };
const release = { tagName: "v0.15.0", targetCommitish: "abcdef1234567890", publishedAt: "2026-12-12", body: "Release notes" };

it.each(["install", "rollback"])("requires explicit %s confirmation and binds it to the reported installed build", async operation => {
  invoke.mockImplementation(async command => {
    if (command === "update_status") return status;
    if (command === "check_updates") return release;
    if (command === "apply_update") return { ...status, installed: operation === "install" ? "new-app" : "backup" };
    throw Error("Unexpected call " + command);
  });
  const ui = render(<Updates running={false}/>);
  fireEvent.click(await screen.findByText("Check for updates"));
  await screen.findByText("Release notes");
  const action = operation === "install" ? "Install v0.15.0" : "Roll back to backup";
  click(action);
  click("Cancel");
  expect(screen.queryByLabelText("Confirm build change")).toBeNull();
  expect(calls("apply_update")).toHaveLength(0);
  click(action);
  ui.rerender(<Updates running/>);
  expect(button("Confirm " + operation).disabled).toBe(true);
  ui.rerender(<Updates running={false}/>);
  click("Confirm " + operation);
  await screen.findByText(/Quit and reopen/);
  expect(calls("apply_update")).toEqual([{ pageKey, tag: operation === "install" ? release.tagName : null, expected: "local-app" }]);
  expect(button("Roll back to backup").disabled).toBe(true);
  expect(sameBuild(status.build, release.targetCommitish)).toBe(false);
  expect(sameBuild("0.14.0+abcdef1", release.targetCommitish)).toBe(true);
});

it("restores a named local layout after remount and persists deletion", () => {
  const key = "codypendent.desktop.agentWidth";
  localStorage.setItem(key, "39");
  const mod: Mod = { ...defaults, dock: "bottom", accent: "midnight", pinned: ["files", "debug", "changes"] };
  const update = vi.fn(), open = vi.fn(), sizes = vi.fn();
  const first = render(<Layouts mod={mod} pane="debug" update={update} open={open}/>);
  fireEvent.change(screen.getByLabelText("Layout name"), { target: { value: "  My tools  " } });
  click("Save layout");
  first.unmount();
  localStorage.setItem(key, "22");
  const second = render(<Layouts mod={defaults} pane="files" update={update} open={open}/>);
  window.addEventListener("cody-layout-sizes", sizes);
  try { click("My tools"); } finally { window.removeEventListener("cody-layout-sizes", sizes); }
  expect(sizes.mock.calls[0][0].detail).toEqual({ [key]: 39 });
  expect(update).toHaveBeenCalledWith(mod);
  expect(open).toHaveBeenCalledWith("debug");
  click("Remove layout My tools");
  second.unmount();
  render(<Layouts mod={defaults} pane="files" update={update} open={open}/>);
  expect(screen.queryByText("My tools")).toBeNull();
});

it("detaches a browser with its current URL and ignores messages for another repository", async () => {
  const postMessage = vi.fn(), close = vi.fn(), ask = vi.fn(), change = vi.fn();
  let send!: (data: unknown) => void;
  vi.stubGlobal("BroadcastChannel", class {
    postMessage = postMessage;
    close = close;
    set onmessage(handler: (event: { data: unknown }) => void) { send = data => handler({ data }); }
  });
  function Fixture() {
    usePanelActions(repository, ask, change, true, "run-1");
    return <PopOut panel="browser" address={url}/>;
  }
  const ui = render(<Fixture/>);
  click("Detach browser");
  expect(calls("detach_panel")).toEqual([{ pageKey, panel: "browser", address: url }]);
  send({ type: "ready" });
  expect(postMessage).toHaveBeenLastCalledWith({ type: "workspace", repository, running: true, runId: "run-1" });
  send({ type: "draft", repository: "/other", text: "unrelated" });
  send({ type: "open", repository: "/other", path: "file.ts", line: 8 });
  expect(ask).not.toHaveBeenCalled();
  expect(openFile).not.toHaveBeenCalled();
  send({ type: "draft", repository, text: "Review" });
  send({ type: "open", repository, path: "file.ts", line: 8 });
  expect(ask).toHaveBeenCalledWith("Review");
  expect(change).toHaveBeenCalledWith("files");
  expect(openFile).toHaveBeenCalledWith(repository, "file.ts", 8);
  ui.unmount();
  expect(close).toHaveBeenCalled();
});
