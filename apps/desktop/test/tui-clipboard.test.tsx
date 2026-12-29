import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { TuiClipboard } from "../src/components/workbench/TuiClipboard.js";
import { bindTuiSelection, transcriptSelection } from "../src/components/workbench/tuiSelection.js";

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

it("copies a shell continuation without the sidebar and pastes it as one bracketed draft", async () => {
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
  vi.stubGlobal("matchMedia", () => ({
    matches: false, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {},
  }));
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
  const { Terminal } = await import("@xterm/xterm");
  const term = new Terminal({ cols: 150, rows: 20, macOptionClickForcesSelection: true });
  const host = document.createElement("div");
  document.body.append(host);
  term.open(host);
  const unbind = bindTuiSelection(host, term);
  const bar = render(<TuiClipboard term={term}/>);
  const writeText = vi.fn(async (_text: string) => {});
  const previous = Object.getOwnPropertyDescriptor(navigator, "clipboard");
  const first = "uv run adapt tui result.json " + String.fromCharCode(92);
  const second = "  --checkpoint trials.jsonl";
  const wanted = first + "\n" + second;
  Object.defineProperty(navigator, "clipboard", { configurable: true,
    value: { writeText, readText: async () => wanted } });
  try {
    const row = (text: string) => ("      " + text).padEnd(104) + "│ CHECKS";
    const data: string[] = [];
    term.onData(value => data.push(value));
    await new Promise<void>(done => term.write("\x1b[?1049h\x1b[?1003h\x1b[?1006h\x1b[?2004h" +
      row(first) + "\r\n" + row(second), done));
    act(() => term.select(6, 0, 150 + second.length));
    expect(transcriptSelection(term)).toBe(wanted);
    const button = screen.getByRole("button", { name: "Copy" });
    await waitFor(() => expect((button as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(button);
    await waitFor(() => expect(writeText).toHaveBeenCalledWith(wanted));
    fireEvent.keyDown(term.textarea!, { key: "c", metaKey: true });
    await waitFor(() => expect(writeText).toHaveBeenCalledTimes(2));
    fireEvent.click(screen.getByRole("button", { name: "Paste" }));
    await waitFor(() => expect(data).toEqual(["\x1b[200~" + first + "\r" + second + "\x1b[201~"]));
    act(() => term.select(6, 0, 6));
    expect(transcriptSelection(term)).toBe("uv run");
  } finally {
    bar.unmount();
    unbind();
    term.dispose();
    host.remove();
    if (previous) Object.defineProperty(navigator, "clipboard", previous);
    else Reflect.deleteProperty(navigator, "clipboard");
  }
});
