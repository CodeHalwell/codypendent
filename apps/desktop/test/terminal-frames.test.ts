import { afterEach, expect, it, vi } from "vitest";
import { watchTerminalFrames } from "../src/components/workbench/terminalFrames.js";

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

// Exercise the installed renderer. A mocked Terminal.refresh() would miss a
// queued xterm frame that prevents any subsequent output from appearing.
it("paints new PTY rows when WebKit parks xterm's own frame", async () => {
  vi.stubGlobal("matchMedia", () => ({
    matches: false, addListener() {}, removeListener() {}, addEventListener() {}, removeEventListener() {},
  }));
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
  let id = 0;
  vi.spyOn(window, "requestAnimationFrame").mockImplementation(() => ++id);
  const { Terminal } = await import("@xterm/xterm");
  const host = document.body.appendChild(document.createElement("div"));
  const term = new Terminal({ cols: 40, rows: 4 });
  term.open(host);
  const stop = watchTerminalFrames(term);
  const rows = () => host.querySelector(".xterm-rows")?.textContent;
  const write = (text: string) => new Promise<void>(resolve => term.write(text, resolve));
  try {
    await write("Workbench");
    await vi.waitFor(() => expect(rows()).toContain("Workbench"));
    await write("\r\x1b[KFocus");
    await vi.waitFor(() => expect(rows()).toContain("Focus"));
    expect(rows()).not.toContain("Workbench");
    await write("\r\x1b[KStudio");
    stop();
    await new Promise(resolve => setTimeout(resolve, 110));
    expect(rows()).not.toContain("Studio");
  } finally {
    stop();
    term.dispose();
    host.remove();
  }
});
