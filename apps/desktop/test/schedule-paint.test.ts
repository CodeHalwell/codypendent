import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { schedulePaint } from "../src/schedulePaint.js";

let frame: FrameRequestCallback;
beforeEach(() => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  vi.spyOn(window, "requestAnimationFrame").mockImplementation(cb => { frame = cb; return 14; });
  vi.spyOn(window, "cancelAnimationFrame").mockImplementation(() => {});
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.useRealTimers();
});

it.each(["frame", "timer", "focus", "visibility", "unmount"])(
  "runs a queued update at most once when %s wins",
  (first) => {
    const draw = vi.fn();
    const cancel = schedulePaint(draw);
    if (first === "frame") frame(0);
    if (first === "timer") vi.advanceTimersByTime(80);
    if (first === "focus") window.dispatchEvent(new Event("focus"));
    if (first === "visibility") document.dispatchEvent(new Event("visibilitychange"));
    if (first === "unmount") cancel();
    const count = first === "unmount" ? 0 : 1;
    expect(draw).toHaveBeenCalledTimes(count);
    expect(window.cancelAnimationFrame).toHaveBeenCalledWith(14);
    frame(100);
    vi.advanceTimersByTime(100);
    window.dispatchEvent(new Event("focus"));
    document.dispatchEvent(new Event("visibilitychange"));
    expect(draw).toHaveBeenCalledTimes(count);
    expect(vi.getTimerCount()).toBe(0);
  },
);
