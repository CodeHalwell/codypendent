import type { Terminal } from "@xterm/xterm";

// Ratatui paints a full screen. A normal multiline xterm selection includes the
// sidebar, centring spaces and the continuation gutters on every physical row.
export function transcriptSelection(term: Terminal): string {
  const range = term.getSelectionPosition();
  if (!range || range.start.y === range.end.y) return term.getSelection();
  const { start, end } = range;
  const line = (y: number) => term.buffer.active.getLine(y);
  // Match the actual vertical separator, never split on a shell pipe or a table.
  const edge = term.cols - Math.min(46, Math.floor(term.cols / 3));
  const divided = term.cols >= 92 &&
    [start.y, end.y].every(y => line(y)?.getCell(edge)?.getChars() === "│");
  const sidebar = divided && start.x > edge;
  const right = divided && !sidebar ? edge : term.cols;
  const left = sidebar ? edge + 1 : 0;
  const rows: string[] = [];
  for (let y = start.y; y <= end.y; y++) {
    // xterm trims at the end of the physical row, not before a sidebar.
    const stop = y === end.y ? Math.min(end.x, right) : right;
    rows.push(line(y)?.translateToString(true, left, stop).trimEnd() ?? "");
  }
  const margin = Math.min(...rows.filter(row => row.trim()).map(row => row.search(/\S/)), term.cols);
  rows[0] = line(start.y)?.translateToString(true, start.x, right).trimEnd() ?? "";
  return rows.map((row, i) => i ? row.slice(margin) : row).join("\n");
}

// Keep native TUI clicks and wheel events. Only a drag should override the PTY's
// mouse reporting. xterm uses Option on macOS and Shift elsewhere for selection.
export function bindTuiSelection(host: HTMLElement, term: Terminal) {
  let pending: MouseEvent | undefined;
  let replaying = false;
  const cancel = () => { pending = undefined; };
  function down(event: MouseEvent) {
    if (replaying || event.button !== 0 || event.altKey || event.shiftKey || event.metaKey ||
        event.ctrlKey || term.modes.mouseTrackingMode === "none") return;
    event.stopPropagation();
    event.preventDefault();
    term.focus();
    pending = event;
  }
  function replay(drag: boolean) {
    const event = pending;
    cancel();
    if (!event || !(event.target instanceof Element) || !host.contains(event.target)) return;
    replaying = true;
    try {
      event.target.dispatchEvent(new MouseEvent("mousedown", {
        bubbles: true, cancelable: true, view: window, button: 0, buttons: 1,
        clientX: event.clientX, clientY: event.clientY, detail: drag ? 1 : event.detail,
        altKey: drag, shiftKey: drag,
      }));
    } finally { replaying = false; }
  }
  function move(event: MouseEvent) {
    if (!pending) return;
    if (!(event.buttons & 1)) return cancel();
    if (Math.hypot(event.clientX - pending.clientX, event.clientY - pending.clientY) >= 3) replay(true);
  }
  function up(event: MouseEvent) {
    if (event.button === 0 && pending) replay(false);
  }
  function copy(event: ClipboardEvent) {
    if (!event.clipboardData || !term.hasSelection()) return;
    event.clipboardData.setData("text/plain", transcriptSelection(term));
    event.preventDefault();
    event.stopPropagation();
  }
  host.addEventListener("mousedown", down, true);
  host.addEventListener("copy", copy, true);
  document.addEventListener("mousemove", move, true);
  document.addEventListener("mouseup", up, true);
  window.addEventListener("blur", cancel);
  return () => {
    host.removeEventListener("mousedown", down, true);
    host.removeEventListener("copy", copy, true);
    document.removeEventListener("mousemove", move, true);
    document.removeEventListener("mouseup", up, true);
    window.removeEventListener("blur", cancel);
  };
}
