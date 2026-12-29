import { describe, expect, it, vi } from "vitest";
import type { IBuffer, Terminal } from "@xterm/xterm";
import { findMark, joinMark } from "../src/components/workbench/terminalPixels.js";

const rows = [
  "  █▄        ▄█  ",
  " ▄███▄    ▄███▄ ",
  " ██▀▀██████████ ",
  "▄███▄ ▀████████▄",
  "███▀ ▄██▀▀▀▀▀███",
  "▀███████▄▄▄▄▄██▀",
  "  ▀▀████████▀▀  ",
];

function buffer(lines: string[]) {
  return {
    viewportY: 12,
    getLine(index: number) {
      const text = lines[index - 12];
      if (!text) return;
      return {
        translateToString: () => text.trimEnd(),
        getCell: (col: number) => ({
          isBgRGB: () => true, isFgRGB: () => true,
          getBgColor: () => 0x101115, getFgColor: () => 0xff935e, getChars: () => text[col],
        }),
      };
    },
  } as unknown as IBuffer;
}

describe("terminal logo rendering", () => {
  it("recognises the narrow and wide mark without matching ordinary blocks", () => {
    const compact = rows.map(line => "    " + line);
    expect(findMark(buffer(["", ...compact]), 10)).toEqual({ x: 4, y: 1, width: 16 });
    expect(findMark(buffer(compact.map(line => line + "    " + (line === compact[0] ? "" : "▄▄▄"))), 8))
      .toEqual({ x: 4, y: 0, width: 73 });
    expect(findMark(buffer([rows[0], "output", ...rows.slice(2)]), 7)).toBeUndefined();
    expect(findMark(buffer(compact), 6)).toBeUndefined();
  });

  it("joins block edges and removes the overlay when the terminal changes", () => {
    const host = document.createElement("div");
    host.innerHTML = '<div class="xterm-screen"></div>';
    const frames = [...rows];
    let render = () => {};
    const dispose = vi.fn(), fillRect = vi.fn();
    const get = vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue({ fillRect } as unknown as CanvasRenderingContext2D);
    try {
      const term = { rows: 7, cols: 16, buffer: { active: buffer(frames) },
        onRender: (cb: () => void) => { render = cb; return { dispose }; } } as unknown as Terminal;
      const close = joinMark(term, host);
      render();
      expect(host.querySelector("canvas")?.width).toBe(16);
      expect(fillRect).toHaveBeenCalledWith(2, 0, 1, 2);
      expect(fillRect).toHaveBeenCalledWith(3, 1, 1, 1);
      frames[3] = "Something else";
      render();
      expect(host.querySelector("canvas")).toBeNull();
      close?.();
      expect(dispose).toHaveBeenCalledOnce();
    } finally { get.mockRestore(); }
  });
});
