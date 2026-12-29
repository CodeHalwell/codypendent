import type { Target } from "./language/client.js";

export interface OutlineEntry { name: string; line: number; character?: number }

export function score(value: string, query: string) {
  const path = value.toLowerCase();
  const base = path.slice(path.lastIndexOf("/") + 1);
  if (path === query) return 0;
  if (base === query) return 1;
  if (base.startsWith(query)) return 2;
  if (path.startsWith(query)) return 3;
  if (base.includes(query)) return 4;
  if (path.includes(query)) return 5;
  let next = 0;
  let gaps = 0;
  for (const part of query) {
    const at = path.indexOf(part, next);
    if (at < 0) return Infinity;
    if (at > next && !"/_.- ".includes(path[at - 1])) gaps += at - next;
    next = at + part.length;
  }
  return 6 + gaps;
}

export function ranked<T>(items: readonly T[], term: string, text: (item: T) => string) {
  const query = term.trim().toLowerCase();
  if (!query) return items.slice(0, 60);
  const matches = [];
  for (const item of items) {
    const rank = score(text(item), query);
    if (Number.isFinite(rank)) matches.push({ item, rank });
  }
  return matches.sort((a, b) => a.rank - b.rank).slice(0, 60).map(match => match.item);
}

export function quickMatches(raw: string, files: readonly string[], current: string | null,
  outline: readonly OutlineEntry[]): Target[] {
  const query = raw.trim();
  if (query.startsWith("@")) {
    if (!current) return [];
    return ranked(outline, query.slice(1), symbol => symbol.name)
      .map(({ name, line, character = 0 }) => ({ name, line, character, path: current }));
  }
  const suffix = /:(\d{1,9})(?::(\d{1,9}))?$/.exec(query);
  const term = query.slice(0, suffix?.index).replaceAll("\\", "/").replace(/^\.\//, "");
  const line = Math.max(0, Number(suffix?.[1] ?? 1) - 1);
  const character = Math.max(0, Number(suffix?.[2] ?? 1) - 1);
  const paths = suffix && !term ? (current ? [current] : []) : ranked(files, term, path => path);
  return paths.map(path => ({ path, line, character }));
}
