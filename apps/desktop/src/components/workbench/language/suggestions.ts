import type { Completion, Position } from "./client.js";

export function positionAt(text: string, offset: number): Position {
  const before = text.slice(0, offset);
  return { line: before.split("\n").length - 1, character: before.length - before.lastIndexOf("\n") - 1 };
}

export function offsetAt(text: string, position: Position) {
  const lines = text.split("\n");
  if (position.line >= lines.length) return text.length;
  const before = lines.slice(0, position.line).join("\n");
  return before.length + (position.line ? 1 : 0) + Math.min(position.character, lines[position.line].length);
}

function prefix(text: string, caret: number) {
  return text.slice(0, caret).match(/[\p{L}\p{N}_$]+$/u)?.[0] ?? "";
}

export function suggestions(items: Completion[], text: string, caret: number) {
  const word = prefix(text, caret).toLowerCase();
  const matching = items.filter(item => item.label.toLowerCase().startsWith(word));
  return (matching.length ? matching : items).slice(0, 60);
}

export function complete(text: string, caret: number, item: Completion) {
  const lineStart = text.lastIndexOf("\n", caret - 1) + 1;
  const lineEnd = text.indexOf("\n", caret);
  const start = lineStart + (item.start ?? -1);
  const end = lineStart + (item.end ?? -1);
  const valid = start >= lineStart && start <= caret && end >= caret && end <= (lineEnd < 0 ? text.length : lineEnd);
  const from = valid ? start : caret - prefix(text, caret).length;
  const inserted = item.insertText.replace(/\r\n?/g, "\n");
  return { value: text.slice(0, from) + inserted + text.slice(valid ? end : caret), caret: from + inserted.length };
}

export function visualColumn(text: string) {
  let width = 0;
  for (const ch of text) width += ch === "\t" ? 4 - width % 4 : 1;
  return width;
}

export function mousePosition(area: HTMLTextAreaElement, x: number, y: number, lines: string[]) {
  const bounds = area.getBoundingClientRect();
  const cell = area.offsetLeft / 7;
  if (!cell) return;
  const row = parseFloat(getComputedStyle(area).lineHeight);
  const line = Math.floor((y - bounds.top - 7 + area.scrollTop) / row);
  const column = Math.floor((x - bounds.left + area.scrollLeft) / cell);
  const value = lines[line];
  if (!value || column < 0) return;
  let visual = 0, character = 0;
  for (const ch of value) {
    visual += ch === "\t" ? 4 - visual % 4 : 1;
    if (visual > column) return ch.trim() ? { line, character } : undefined;
    character += ch.length;
  }
}
