import type { Terminal } from "@xterm/xterm";

// xterm 6 queues its own animation frame. Calling the public refresh() while
// that frame is parked only widens its dirty range. Keep the compatibility
// boundary local and fall back to xterm's normal scheduling on other versions.
type RowQueue = { _animationFrame?: number; _innerRefresh?: () => void };
type Renderer = { _core?: { _renderService?: { _renderDebouncer?: RowQueue } } };

export function watchTerminalFrames(term: Terminal): () => void {
  const queue = (term as Renderer)._core?._renderService?._renderDebouncer;
  if (!queue || typeof queue._innerRefresh !== "function") return () => {};
  let timer: number | undefined;
  function check() {
    if (timer !== undefined || typeof queue?._animationFrame !== "number") return;
    const frame = queue._animationFrame;
    timer = window.setTimeout(() => {
      timer = undefined;
      if (queue._animationFrame !== frame) {
        // A newer write arrived while the previous frame was painting.
        check();
        return;
      }
      window.cancelAnimationFrame(frame);
      queue._innerRefresh?.();
    }, 80);
  }
  const parsed = term.onWriteParsed(check);
  check();
  return () => {
    parsed.dispose();
    window.clearTimeout(timer);
  };
}
