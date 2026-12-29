import type { IBuffer, Terminal } from "@xterm/xterm";

const ears = "█▄        ▄█";
const heights: Record<string, [number, number]> = { "█": [0, 2], "▀": [0, 1], "▄": [1, 1] };

function colour(rgb: number) {
  return "#" + rgb.toString(16).padStart(6, "0");
}

export function findMark(buffer: IBuffer, rows: number) {
  for (let y = 0; y <= rows - 7; y++) {
    const line = buffer.getLine(buffer.viewportY + y)?.translateToString(true);
    if (line?.trim() !== ears) continue;
    const x = line.indexOf(ears) - 2;
    const next = buffer.getLine(buffer.viewportY + y + 1)?.translateToString(true) ?? "";
    if (x < 0 || !next.startsWith("▄███▄    ▄███▄", x + 1)) continue;
    return { x, y, width: next.length > x + 16 ? 73 : 16 };
  }
}

function paint(canvas: HTMLCanvasElement, buffer: IBuffer, { x, y, width }: NonNullable<ReturnType<typeof findMark>>) {
  const ctx = canvas.getContext("2d");
  const corner = buffer.getLine(buffer.viewportY + y)?.getCell(x);
  if (!ctx || !corner?.isBgRGB()) return false;
  canvas.width = width;
  canvas.height = 14;
  ctx.fillStyle = colour(corner.getBgColor());
  ctx.fillRect(0, 0, width, 14);
  for (let row = 0; row < 7; row++) {
    const line = buffer.getLine(buffer.viewportY + y + row);
    if (!line) return false;
    for (let col = 0; col < width; col++) {
      const cell = line.getCell(x + col);
      const char = cell?.getChars();
      if (!char || char === " ") continue;
      if (!cell?.isFgRGB() || !heights[char]) return false;
      const [offset, height] = heights[char];
      ctx.fillStyle = colour(cell.getFgColor());
      ctx.fillRect(col, row * 2 + offset, 1, height);
    }
  }
  return true;
}

// Join half-blocks across font leading while keeping the PTY text selectable.
export function joinMark(term: Terminal, host: HTMLElement) {
  const screen = host.querySelector<HTMLElement>(".xterm-screen");
  if (!screen) return;
  const canvas = document.createElement("canvas");
  canvas.ariaHidden = "true";
  canvas.style.cssText = "position:absolute;pointer-events:none;image-rendering:pixelated;z-index:1";
  const subscription = term.onRender(() => {
    const buffer = term.buffer.active;
    const mark = findMark(buffer, term.rows);
    if (!mark || !paint(canvas, buffer, mark)) return canvas.remove();
    const { x, y, width } = mark;
    Object.assign(canvas.style, {
      left: x / term.cols * 100 + "%", top: y / term.rows * 100 + "%",
      width: width / term.cols * 100 + "%", height: 7 / term.rows * 100 + "%",
    });
    if (!canvas.isConnected) screen.append(canvas);
  });
  return () => { subscription.dispose(); canvas.remove(); };
}
