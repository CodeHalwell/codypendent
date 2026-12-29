/**
 * WebKit can park animation frames when a native window is covered. Race
 * just this pending update against a timer and flush it when focus returns.
 * No interval, animation loop, or overrides of the browser frame API.
 */
export function schedulePaint(draw: () => void): () => void {
  let pending = true;
  const frame = window.requestAnimationFrame(flush);
  const deadline = window.setTimeout(flush, 80);
  window.addEventListener("focus", flush);
  document.addEventListener("visibilitychange", restore);

  function restore() {
    if (!document.hidden) flush();
  }

  function cancel() {
    if (!pending) return;
    pending = false;
    window.cancelAnimationFrame(frame);
    window.clearTimeout(deadline);
    window.removeEventListener("focus", flush);
    document.removeEventListener("visibilitychange", restore);
  }

  function flush() {
    if (!pending) return;
    cancel();
    draw();
  }

  return cancel;
}
