import { syntaxTree } from "@codemirror/language";
import type { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { useLayoutEffect, useState, type RefObject } from "react";

interface Scope { number: number; title: string; from: number }
const declaration = /^(?:(?:Function|Class|Interface|Method|Enum|Namespace|Module|Struct|Trait|Impl|Type|Object|ArrowFunction)(?:Declaration|Definition|Expression|Item)?|FunctionDef|ClassDef|Element|JSXElement)$/;

export function scopesAt(state: EditorState, position: number): Scope[] {
  const first = state.doc.lineAt(position);
  if (first.number === 1) return [];
  const rows: Scope[] = [];
  const tree = syntaxTree(state);
  const leaf = tree.resolveInner(position, 1);
  for (let node: typeof leaf | null = leaf; node && rows.length < 3; node = node.parent) {
    if (!declaration.test(node.name) || node.to <= position) continue;
    const line = state.doc.lineAt(node.from);
    if (line.number >= first.number || rows.at(-1)?.number === line.number) continue;
    rows.push({ number: line.number, title: line.text.trim().slice(0, 240), from: line.from });
  }
  return rows.reverse();
}

export function useStickyScopes(current: RefObject<EditorView | null>, enabled: boolean) {
  const [rows, setRows] = useState<Scope[]>([]);
  useLayoutEffect(() => {
    const view = current.current;
    if (!enabled || !view) { setRows([]); return; }
    let frame = 0;
    function measure() {
      frame = 0;
      if (!view || current.current !== view) return;
      const y = Math.max(0, view.scrollDOM.scrollTop - view.documentPadding.top);
      const next = scopesAt(view.state, view.lineBlockAtHeight(y).from);
      setRows(old => old.length === next.length && old.every((row, i) =>
        row.from === next[i].from && row.number === next[i].number && row.title === next[i].title) ? old : next);
    }
    const schedule = () => { frame ||= requestAnimationFrame(measure); };
    schedule();
    view.scrollDOM.addEventListener("scroll", schedule);
    const observer = new MutationObserver(schedule);
    observer.observe(view.contentDOM, { childList: true, subtree: true, characterData: true });
    return () => {
      observer.disconnect();
      view.scrollDOM.removeEventListener("scroll", schedule);
      cancelAnimationFrame(frame);
    };
  }, [current, enabled]);
  function jump(row: Scope) {
    const view = current.current;
    if (!view || row.from > view.state.doc.length) return;
    view.focus();
    view.dispatch({ selection: { anchor: row.from }, effects: EditorView.scrollIntoView(row.from, { y: "start" }) });
  }
  return { rows, jump };
}

export function observeMapTheme(refresh: () => void) {
  const observer = new MutationObserver(refresh);
  observer.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme"] });
  const system = window.matchMedia?.("(prefers-color-scheme: light)");
  system?.addEventListener("change", refresh);
  return () => {
    observer.disconnect();
    system?.removeEventListener("change", refresh);
  };
}

export function mapGutters(problems: ReadonlyMap<number, number>, bookmarks?: ReadonlySet<number>) {
  const warnings: Record<number, string> = {}, marks: Record<number, string> = {};
  if (!problems.size && !bookmarks?.size) return [warnings, marks];
  const style = getComputedStyle(document.documentElement);
  const colour = (role: string) => style.getPropertyValue("--cody-" + role).trim();
  const error = colour("danger-soft"), warning = colour("warning-text"), info = colour("teal"), bookmark = colour("purple-text");
  for (const [line, level] of problems) warnings[line + 1] = level === 1 ? error : level === 2 ? warning : info;
  for (const line of bookmarks ?? []) marks[line + 1] = bookmark;
  return [warnings, marks];
}
