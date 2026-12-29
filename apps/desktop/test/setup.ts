import { cleanup } from "@testing-library/react";
import { afterEach } from "vitest";

// Node >= 26 exposes an experimental global `localStorage` getter that yields
// undefined without `--localstorage-file`, and its presence makes the vitest
// jsdom environment skip installing its own storage — so tests either crash on
// `localStorage.clear()` or share one backing file across test files. Install
// a per-file in-memory Storage unconditionally (setup runs once per file).
const memoryStorage = (): Storage => {
  const values = new Map<string, string>();
  return {
    get length() {
      return values.size;
    },
    clear: () => values.clear(),
    getItem: (key: string) => values.get(key) ?? null,
    key: (index: number) => [...values.keys()][index] ?? null,
    removeItem: (key: string) => void values.delete(key),
    setItem: (key: string, value: string) => void values.set(key, String(value)),
  };
};
Object.defineProperty(globalThis, "localStorage", {
  value: memoryStorage(),
  configurable: true,
  writable: true,
});

Element.prototype.scrollIntoView = () => undefined;

// CodeMirror measures text ranges on animation frames. jsdom doesn't lay out
// text, so use the empty DOMRectList of a detached element for its ranges.
Range.prototype.getClientRects ??= () => document.createElement("span").getClientRects();
Range.prototype.getBoundingClientRect ??= () => new DOMRect();

afterEach(() => cleanup());
