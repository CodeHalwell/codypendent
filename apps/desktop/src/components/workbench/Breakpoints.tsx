import { useState } from "react";
import type { BreakpointFile } from "./developerTools.js";

type FileState = { lines: number[]; conditions: Record<number, string> };
const empty: FileState = { lines: [], conditions: {} };

function toFile(path: string, state: FileState): BreakpointFile {
  const { lines, conditions } = state;
  const active = Object.fromEntries(lines.filter((n) => conditions[n]?.trim()).map((n) => [n, conditions[n].trim()]));
  return { path, lines, ...(Object.keys(active).length ? { conditions: active } : {}) };
}

function compatible(entry: string, candidate: string) {
  if (
    !candidate ||
    candidate.length > 640 ||
    candidate.includes("\\") ||
    candidate.split("/").some((s) => !s || s === "." || s === "..")
  )
    return false;
  return entry.endsWith(".py") ? candidate.endsWith(".py") : /\.[cm]?[jt]s$/.test(candidate);
}

export function useBreakpoints(entry: string) {
  const [sessions, save] = useState(new Map<string, Map<string, FileState>>());
  const [view, select] = useState({ entry, path: entry });
  const path = entry === view.entry ? view.path : entry;
  const files = sessions.get(entry) ?? new Map<string, FileState>();
  const read = (file: string) => files.get(file) ?? empty;
  const current = read(path);
  const modules = [...files]
    .filter(([file, state]) => file !== entry && state.lines.length)
    .map(([file, state]) => toFile(file, state));
  const points = toFile(entry, read(entry));
  const count = points.lines.length + modules.reduce((n, m) => n + m.lines.length, 0);
  const error = modules.length > 15 || count > 100 ? "Set up to 100 breakpoints across 16 files." : "";
  function update(next: FileState) {
    const nextFiles = new Map(files);
    if (next.lines.length) nextFiles.set(path, next);
    else nextFiles.delete(path);
    save((previous) => new Map(previous).set(entry, nextFiles));
  }
  function toggle(line: number) {
    if (!current.lines.includes(line)) {
      update({ ...current, lines: [...current.lines, line].sort((a, b) => a - b) });
      return;
    }
    const conditions = { ...current.conditions };
    delete conditions[line];
    update({ lines: current.lines.filter((n) => n !== line), conditions });
  }
  return {
    path,
    read,
    current,
    toggle,
    error,
    entry,
    count,
    modules,
    request: { ...points, ...(modules.length ? { modules } : {}) },
    select: (next: string) => select({ entry, path: next }),
    edit: (conditions: Record<number, string>) => update({ ...current, conditions }),
    clear: () =>
      save((old) => {
        const next = new Map(old);
        next.delete(entry);
        return next;
      }),
  };
}

export function BreakpointFiles({ model }: { model: ReturnType<typeof useBreakpoints> }) {
  const [draft, set] = useState("");
  const { entry, path, read, modules, count, error } = model;
  const candidate = draft.trim();
  const valid = compatible(entry, candidate);
  const paths = new Set([entry, ...modules.map((file) => file.path), path]);
  return (
    <section className="dev-suite">
      <form
        className="dev-row"
        onSubmit={(e) => {
          e.preventDefault();
          if (valid) {
            model.select(candidate);
            set("");
          }
        }}
      >
        <input
          aria-label="Breakpoint source file"
          list="debug-files"
          value={draft}
          onChange={(e) => set(e.target.value)}
          placeholder="Imported module in this project"
        />
        <button type="submit" disabled={!valid}>
          Show source
        </button>
        {count > 0 && (
          <button type="button" onClick={model.clear}>
            Clear breakpoints ({count})
          </button>
        )}
      </form>
      {candidate && !valid && <p>Choose a relative project path for the same runtime as the entry.</p>}
      {error && <div role="alert">{error}</div>}
      <div className="dev-row">
        {[...paths].map((file) => (
          <button type="button" key={file} aria-pressed={file === path} onClick={() => model.select(file)}>
            <bdi>
              {file === entry && "Entry · "}
              {file}
            </bdi>{" "}
            · {read(file).lines.length}
          </button>
        ))}
      </div>
    </section>
  );
}
