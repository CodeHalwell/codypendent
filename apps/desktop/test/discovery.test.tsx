import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Everywhere } from "../src/components/workbench/Everywhere.js";
import { importPreferences, StudioSettings } from "../src/components/workbench/StudioSettings.js";
import { defaults } from "../src/components/workbench/preferences.js";
import { readEditorSettings } from "../src/components/workbench/useEditorPreferences.js";

const native = vi.hoisted(() => vi.fn());
const subscribe = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/event", () => ({ listen: subscribe }));
vi.mock("@tauri-apps/api/core", async original => ({
  ...await original<typeof import("@tauri-apps/api/core")>(),
  invoke: native,
}));
const site = { name: "retry", path: "src/auth.rs", kind: "function", line: 9 };
const linked = { name: "send", path: "src/net.rs", kind: "function", line: 16 };
const report = {
  result: { total: 1, entries: [{ site, reasons: ["exact symbol"],
    links: [{ relation: "calls", site: linked, evidence: "same-file syntax", via: "retry" }] }],
    ranking: "fixture" },
  scan: { files: 48, symbols: 178, reused: 12, limited: false, skipped: 1, syntax_errors: 0 },
};
beforeEach(() => {
  window.__CODY_WORKBENCH_PAGE__ = "fixture";
  subscribe.mockReset().mockResolvedValue(() => {});
  native.mockReset().mockImplementation(async command => command === "workspace_folders" ? ["/repo/linked"] : report);
  localStorage.clear();
});
afterEach(() => { delete window.__CODY_WORKBENCH_PAGE__; localStorage.clear(); });

async function search() {
  const props = { open: vi.fn(), run: vi.fn(), ask: vi.fn(), close: vi.fn() };
  render(<Everywhere discover {...props} entries={[]} repository="/repo/main"/>);
  const input = screen.getByRole("searchbox");
  const change = (value: string) => fireEvent.change(input, { target: { value } });
  const submit = () => fireEvent.keyDown(input, { key:"Enter" });
  await screen.findByLabelText("Search checkout");
  return { ...props, change, input, submit };
}

it("runs in the selected root, shows partial results and hands evidence to a draft only", async () => {
  const { change, submit, ask, close, run } = await search();
  fireEvent.change(screen.getByLabelText("Search checkout"), {target:{value:"/repo/linked"}});
  fireEvent.click(screen.getByLabelText("Local semantic search"));
  change("retry"); submit();
  await screen.findByText(/Partial scan/);
  expect(native).toHaveBeenCalledWith("workspace_discover", expect.objectContaining({ repository:"/repo/linked", semantic:true, offset:0 }));
  fireEvent.click(screen.getByText("Add evidence to chat"));
  expect(ask.mock.calls[0][0]).toMatch(/linked checkout.*linked/);
  expect(ask.mock.calls[0][0]).toContain("src/net.rs");
  expect(close).toHaveBeenCalledOnce();
  expect(run).not.toHaveBeenCalled();
});

it("traces from an exact definition and converts 1-based lines on opening the next hop", async () => {
  const { input, change, submit, open } = await search();
  change("retry"); submit();
  fireEvent.click(await screen.findByText("Trace calls from here"));
  expect((input as HTMLInputElement).value).toBe("src/auth.rs#retry -> ");
  change("src/auth.rs#retry -> send"); submit();
  await screen.findByText("Call path");
  fireEvent.click(screen.getByText("send"));
  expect(open).toHaveBeenCalledWith("/repo/main", {path:"src/net.rs",line:15,character:0});
});

it("discards late results and distinguishes failure from an empty scan", async () => {
  const { change, submit } = await search();
  let resolve!: (v: typeof report) => void;
  native.mockReturnValueOnce(new Promise(done => {resolve=done;}));
  change("old"); submit();
  await screen.findByRole("status");
  change("new");
  await act(async () => resolve(report));
  expect(screen.queryByText("send")).toBeNull();
  native.mockRejectedValueOnce(Error("Checkout unavailable"));
  submit();
  expect((await screen.findByRole("alert")).textContent).toContain("Checkout unavailable");
  expect(screen.queryByText(/No matching definitions/)).toBeNull();
});

it("accepts only recognised settings and never imports auto-save, models or commands", () => {
  expect(importPreferences('{"minimap":{"show":"never"},"vim_mode":true}').editor).toEqual({map:false,vim:true,advanced:true});
  expect(importPreferences('{"editor.stickyScroll.enabled":true,"run":"no"}').editor).toEqual({sticky:true,advanced:true});
  const profile = JSON.stringify({ codypendent:1, editor:{...readEditorSettings(),autosave:true,predict:"unsafe"}, layout:defaults, appearance:"light" });
  const settings=importPreferences(profile);
  expect(settings.editor.autosave).toBeUndefined();
  expect(settings.editor.predict).toBeUndefined();
  expect(settings.appearance).toBe("light");
  expect(() => importPreferences('{"cmd":"run"}')).toThrow(/compatible/);
});
it("filters settings and writes editor options to local preferences", () => {
  render(<StudioSettings close={vi.fn()} run={vi.fn()} appearance="dark" setAppearance={vi.fn()}/>);
  fireEvent.change(screen.getByLabelText("Search settings"), { target:{value:"vim"} });
  expect(screen.queryByText("Share settings")).toBeNull();
  fireEvent.click(screen.getByLabelText("Vim keybindings"));
  expect(readEditorSettings()).toMatchObject({vim:true,advanced:true});
});

it("asks for a refresh rather than mixing results from different snapshots", async () => {
  const { change, submit } = await search();
  native.mockResolvedValueOnce({...report,scan:{...report.scan,snapshot:"first"},result:{...report.result,next_offset:32}});
  change("retry"); submit();
  fireEvent.click(await screen.findByRole("button",{name:"Next"}));
  expect((await screen.findByRole("alert")).textContent).toContain("index changed");
  expect(screen.queryByText("send")).toBeNull();
});

it("filters to a relative path, clears stale hits on change and resets the filter across checkouts", async () => {
  const { change } = await search();
  change("retry");
  const within = screen.getByLabelText<HTMLInputElement>("Limit to folder or file");
  fireEvent.change(within,{target:{value:"src/"}});
  fireEvent.keyDown(within,{key:"Enter"});
  await screen.findByText("1 match");
  expect(native).toHaveBeenCalledWith("workspace_discover",expect.objectContaining({repository:"/repo/main",within:"src/"}));
  fireEvent.change(within,{target:{value:"services"}});
  expect(screen.queryByText("send")).toBeNull();
  fireEvent.change(screen.getByLabelText("Search checkout"),{target:{value:"/repo/linked"}});
  expect(screen.getByLabelText<HTMLInputElement>("Limit to folder or file").value).toBe("");
});

it("tracks native progress by request id and cancels a pending search including late results", async () => {
  const { change, submit } = await search();
  const notify = subscribe.mock.calls[0][1];
  let finish!: (result: typeof report) => void;
  native.mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
  change("retry");
  submit();
  const requestId = native.mock.calls.at(-1)?.[1].requestId;
  expect(requestId).toBeTruthy();
  act(() => notify({ payload: { id: "previous", done: 9, total: 11, stage: "Stale progress" } }));
  expect(screen.queryByText("Stale progress")).toBeNull();
  act(() => notify({ payload: { id: requestId, done: 7, total: 21, stage: "Parsing" } }));
  expect(screen.getByRole("status").textContent).toContain("Parsing 7 / 21");
  fireEvent.click(screen.getByRole("button", { name: "Cancel search" }));
  expect(native).toHaveBeenCalledWith("workspace_cancel_index", { requestId, pageKey: "fixture" });
  await act(async () => finish(report));
  expect(screen.getByRole("status").textContent).toBe("Search cancelled.");
  expect(screen.queryByText("send")).toBeNull();
});

it("keeps cache preferences scoped to the selected checkout and clears them on request", async () => {
  const { change, submit } = await search();
  const keep = () => screen.getByLabelText<HTMLInputElement>("Keep index on this Mac");
  fireEvent.click(keep());
  native.mockResolvedValueOnce({ ...report, scan: { ...report.scan, files: 1, symbols: 1, file_only: 1,
    vectors: 1, vector_reused: 1, disk_reused: 1, index_note: "Partial cache" } });
  change("retry");
  submit();
  expect(native).toHaveBeenCalledWith("workspace_discover", expect.objectContaining({ persistent: true, semantic: false }));
  await screen.findByText(/1 file · 1 symbol ·/);
  expect(screen.getByText(/1 file preview ·/)).toBeTruthy();
  expect(screen.getByText(/1 vector · 1 reused/)).toBeTruthy();
  expect(screen.getByText("Partial cache")).toBeTruthy();
  fireEvent.change(screen.getByLabelText("Search checkout"), { target: { value: "/repo/linked" } });
  expect(keep().checked).toBe(false);
  fireEvent.change(screen.getByLabelText("Search checkout"), { target: { value: "/repo/main" } });
  expect(keep().checked).toBe(true);
  fireEvent.click(screen.getByRole("button", { name: "Clear index" }));
  await screen.findByText("Local index cleared.");
  expect(keep().checked).toBe(false);
  expect(native).toHaveBeenCalledWith("workspace_forget_index", { pageKey: "fixture", repository: "/repo/main" });
});

it("filters incoming tests and outgoing links, explores qualified definitions and follows real source locations", async () => {
  const { change, submit, open } = await search();
  const test = { name: "test_retry", path: "tests/auth.rs", kind: "test", line: 24 };
  const links = [
    { site: linked, relation: "calls", evidence: "same-file syntax" },
    { site: test, relation: "possible test", evidence: "two syntax hops", via: "main" },
  ];
  native.mockResolvedValueOnce({ ...report, result: { ...report.result, entries: [{ ...report.result.entries[0], links }] } });
  change("retry");
  submit();
  fireEvent.click(await screen.findByRole("button", { name: "Impact map" }));
  fireEvent.click(screen.getByRole("button", { name: "Tests 1" }));
  expect(screen.queryByText("send")).toBeNull();
  expect(screen.getByText("possible test via main")).toBeTruthy();
  native.mockResolvedValueOnce({ ...report, result: { ...report.result, entries: [{ site: { ...test, line: 18 }, links: [] }] } });
  fireEvent.click(screen.getByRole("button", { name: "Explore definition of test_retry" }));
  expect(native).toHaveBeenCalledWith("workspace_discover", expect.objectContaining({ query: "tests/auth.rs#test_retry", semantic: false }));
  await screen.findByRole("button", { name: "Open definition of test_retry" });
  fireEvent.click(screen.getByRole("button", { name: "Previous definition" }));
  expect(screen.getByText("send")).toBeTruthy();
  fireEvent.change(screen.getByLabelText("Symbol kind"), { target: { value: "test" } });
  expect(screen.queryByText("send")).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Next definition" }));
  fireEvent.click(screen.getByRole("button", { name: "Open definition of test_retry" }));
  expect(open).toHaveBeenCalledWith("/repo/main", { path: "tests/auth.rs", line: 17, character: 0 });
});

it("drops an impact map exploration when the selected file snapshot changes", async () => {
  const { change, submit } = await search();
  change("retry");
  submit();
  fireEvent.click(await screen.findByRole("button", { name: "Impact map" }));
  native.mockResolvedValueOnce({ ...report, scan: { ...report.scan, snapshot: "changed" } });
  fireEvent.click(screen.getByRole("button", { name: "Explore definition of send" }));
  expect((await screen.findByRole("alert")).textContent).toContain("index changed");
  expect(screen.queryByRole("button", { name: "Open definition of send" })).toBeNull();
});

it("supports keyboard discovery, carries focus into the map and back to the selected result", async () => {
  const { input, change, submit } = await search();
  const another = { ...report.result.entries[0], site: linked, links: [] };
  native.mockResolvedValueOnce({ ...report, result: { total: 2, entries: [...report.result.entries, another] } });
  change("retry");
  submit();
  await screen.findByRole("button", { name: "Impact map" });
  fireEvent.keyDown(input, { key: "ArrowDown" });
  expect(document.activeElement?.textContent).toContain("retry");
  fireEvent.keyDown(document.activeElement!, { key: "ArrowDown" });
  expect(document.activeElement?.textContent).toContain("send");
  fireEvent.keyDown(document.activeElement!, { key: "ArrowRight" });
  expect(document.activeElement?.textContent).toBe("src/net.rs:16");
  fireEvent.click(screen.getByRole("button", { name: "Impact map" }));
  expect(document.activeElement?.getAttribute("aria-label")).toBe("Open definition of send");
  fireEvent.click(screen.getByRole("button", { name: "Results" }));
  expect(document.activeElement?.textContent).toBe("Impact map");
});

it("rejects oversized live text before local IPC and never carries opt-in across checkouts", async () => {
  const { useDiscoveryBuffers } = await import("../src/components/workbench/discoveryBuffers.js");
  const files = [{ path: "sample.ts", text: "é".repeat(262145) }];
  function Draft() {
    useDiscoveryBuffers("/repo/main", files);
    return null;
  }
  const editor = render(<Draft/>);
  const { change, submit } = await search();
  fireEvent.click(screen.getByLabelText("Include unsaved edits"));
  change("sample");
  submit();
  expect((await screen.findByRole("alert")).textContent).toContain("512 KiB");
  expect(native.mock.calls.some(([name]) => name === "workspace_discover")).toBe(false);
  fireEvent.change(screen.getByLabelText("Search checkout"), { target: { value: "/repo/linked" } });
  const checkbox = screen.getByLabelText<HTMLInputElement>("Include unsaved edits");
  expect(checkbox.disabled).toBe(true);
  expect(checkbox.checked).toBe(false);
  editor.unmount();
});

it("does not carry editor overlays in outgoing requests after the editor closes", async () => {
  const { useDiscoveryBuffers } = await import("../src/components/workbench/discoveryBuffers.js");
  function Draft() {
    useDiscoveryBuffers("/repo/main", [{ path: "a.ts", text: "private local change" }]);
    return null;
  }
  const editor = render(<Draft/>);
  const { change, submit } = await search();
  change("retry");
  fireEvent.click(screen.getByLabelText("Include unsaved edits"));
  editor.unmount();
  submit();
  expect(native.mock.calls.some(([name]) => name === "workspace_discover")).toBe(false);
  fireEvent.click(screen.getByLabelText("Include unsaved edits"));
  submit();
  await screen.findByText("1 match");
  expect(native.mock.calls.at(-1)?.[1]).not.toHaveProperty("buffers");
});

it("requests cancellation of obsolete scans and ignores progress from their ids", async () => {
  const { change, submit } = await search();
  let finish!: (result: typeof report) => void;
  native.mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
  change("first");
  submit();
  const requestId = native.mock.calls.at(-1)?.[1].requestId;
  change("second");
  expect(native).toHaveBeenCalledWith("workspace_cancel_index", { requestId, pageKey: "fixture" });
  submit();
  await screen.findByText("1 match");
  await act(async () => finish({ ...report, result: { ...report.result, entries: [], total: 0 } }));
  expect(screen.getByText("1 match")).toBeTruthy();
});

it("keeps the same file exclusions when exploring a local semantic hit", async () => {
  const { change, submit } = await search();
  fireEvent.click(screen.getByLabelText("Local semantic search"));
  change("retry");
  submit();
  fireEvent.click(await screen.findByRole("button", { name: "Impact map" }));
  native.mockResolvedValueOnce({ ...report, result: { ...report.result, entries: [{ site: linked, links: [] }] } });
  fireEvent.click(screen.getByRole("button", { name: "Explore definition of send" }));
  await screen.findByRole("button", { name: "Open definition of send" });
  expect(native).toHaveBeenCalledWith("workspace_discover", expect.objectContaining({ query: "src/net.rs#send", semantic: true }));
  act(() => { window.dispatchEvent(new StorageEvent("storage", { key: "codypendent.code-index./repo/main", newValue: "true" })); });
  expect((screen.getByLabelText("Keep index on this Mac") as HTMLInputElement).checked).toBe(true);
});
