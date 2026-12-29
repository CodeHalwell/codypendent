import { Bookmark, X } from "lucide-react";
import { useEffect, useEffectEvent, useMemo, useState, type RefObject } from "react";
import type { EditorControl } from "./editorControl.js";
import type { Target } from "./language/client.js";
import { positionAt } from "./language/suggestions.js";
import "./bookmarks.css";

type Mark = Pick<Target, "path" | "line">;
interface Options {
  repository: string;
  path: string | null;
  input: RefObject<EditorControl | null>;
  host: RefObject<HTMLElement | null>;
  ready: boolean;
  active: boolean;
  jump: (target: Target) => void;
  reveal: () => void;
}

function valid(mark: Mark) {
  return typeof mark?.path === "string" && !/[\\:\0]/.test(mark.path)
    && mark.path.split("/").every(name => name && name !== ".." && name !== ".")
    && Number.isSafeInteger(mark.line) && mark.line >= 0;
}

function compare(a: Mark, b: Mark) {
  return a.path === b.path ? a.line - b.line : a.path < b.path ? -1 : 1;
}

function adjacent(marks: Mark[], mark: Mark, direction: number) {
  const ordered = direction < 0 ? [...marks].reverse() : marks;
  return ordered.find(item => compare(item, mark) * direction > 0) ?? ordered[0];
}

function restore(key: string): Mark[] {
  try {
    const saved = JSON.parse(localStorage.getItem(key) ?? "[]");
    if (!Array.isArray(saved)) return [];
    return saved.filter(valid).map(({ path, line }) => ({ path, line })).sort(compare)
      .filter((mark, i, all) => i === 0 || compare(mark, all[i - 1]) !== 0);
  } catch { return []; }
}

function Bookmarks({ marks, open, remove }: {
  marks: Mark[];
  open: (mark: Mark) => void;
  remove: (mark: Mark) => void;
}) {
  return <details open>
    <summary>Bookmarks <span className="ide-mark-count">{marks.length}</span></summary>
    {marks.map(mark => {
      const label = mark.path + ":" + (mark.line + 1);
      const split = mark.path.lastIndexOf("/") + 1;
      return <div key={label} className="ide-bookmark">
        <button type="button" className="wb-row" title={label} aria-label={"Go to bookmark " + label}
          onClick={() => open(mark)}>
          <Bookmark size={13} fill="currentColor" />
          <bdi>{mark.path.slice(split)}</bdi>
          {split > 0 && <bdi className="ide-mark-folder">{mark.path.slice(0, split - 1)}</bdi>}
          <span>{mark.line + 1}</span>
        </button>
        <button type="button" className="wb-icon" title="Remove bookmark" aria-label={"Remove bookmark " + label}
          onClick={() => remove(mark)}><X size={13} /></button>
      </div>;
    })}
  </details>;
}

export function useBookmarks({ repository, path, input, host, active, ready, jump, reveal }: Options) {
  const key = "codypendent.bookmarks:" + repository;
  const [marks, setMarks] = useState(() => restore(key));
  const [temporary, setTemporary] = useState(false);
  const lines = useMemo(() => new Set(marks.filter(item => item.path === path).map(item => item.line)), [marks, path]);

  function save(next: Mark[]) {
    setMarks(next);
    try {
      if (next.length) localStorage.setItem(key, JSON.stringify(next));
      else localStorage.removeItem(key);
      setTemporary(false);
    } catch { setTemporary(true); }
  }
  function remove(mark: Mark) {
    save(marks.filter(item => compare(item, mark) !== 0));
  }
  function open(mark: Mark) {
    if (path === mark.path) reveal();
    jump({ ...mark, character: 0 });
  }
  function act(direction: number) {
    const area = input.current;
    if (!path || !area || !ready) return;
    const offset = area.selectionDirection === "backward" ? area.selectionStart : area.selectionEnd;
    const mark = { path, line: positionAt(area.value, offset).line };
    if (direction) {
      const target = adjacent(marks, mark, direction);
      if (target) open(target);
    } else if (lines.has(mark.line)) remove(mark);
    else save([...marks, mark].sort(compare));
  }

  const shortcut = useEffectEvent((event: KeyboardEvent) => {
    if (event.key !== "F11" || event.metaKey || event.ctrlKey || event.isComposing) return;
    if (!(event.target instanceof Element) ||
      !event.target.closest(".ide-file-pair > .wb-editor:first-child .ide-source :is(textarea, .cm-content)")) return;
    event.preventDefault();
    event.stopPropagation();
    if (!event.repeat) act(event.shiftKey ? 1 : event.altKey ? -1 : 0);
  });
  useEffect(() => {
    const element = host.current;
    if (!element || !active) return;
    element.addEventListener("keydown", shortcut, true);
    return () => element.removeEventListener("keydown", shortcut, true);
  }, [host, active]);

  return {
    lines,
    toggle: ready && path && <button type="button" className="wb-icon" aria-label="Toggle line bookmark"
      aria-keyshortcuts="F11" title="Toggle line bookmark (F11) · Next (Shift+F11) · Previous (Alt+F11)"
      onClick={() => act(0)}><Bookmark size={15} /></button>,
    explorer: <>
      {temporary && <div className="wb-message" role="alert">Could not save bookmarks on this device.</div>}
      {marks.length > 0 && <Bookmarks marks={marks} open={open} remove={remove} />}
    </>,
  };
}
