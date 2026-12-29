import {
  addCursorAbove, addCursorBelow, copyLineDown, copyLineUp, cursorMatchingBracket, defaultKeymap,
  deleteLine, deleteTrailingWhitespace, indentLess, indentMore, insertBlankLine, moveLineDown,
  moveLineUp, selectLine, simplifySelection, toggleBlockComment, toggleComment,
} from "@codemirror/commands";
import { foldAll, foldCode, foldKeymap, unfoldAll, unfoldCode } from "@codemirror/language";
import { searchKeymap, selectNextOccurrence, selectSelectionMatches } from "@codemirror/search";
import type { Command } from "@codemirror/view";

function sortLines(descending: boolean): Command {
  return ({ state, dispatch }) => {
    const { main, ranges } = state.selection;
    if (state.readOnly || ranges.length !== 1 || main.empty) return false;
    const from = state.doc.lineAt(main.from).from;
    const to = state.doc.lineAt(main.to - 1).to;
    const source = state.sliceDoc(from, to);
    if (!source.includes("\n")) return false;
    const collator = new Intl.Collator(undefined, { numeric: true });
    const lines = source.split("\n").sort(collator.compare);
    const insert = (descending ? lines.reverse() : lines).join("\n");
    dispatch({ changes: { from, to, insert }, selection: { anchor: from, head: to }, userEvent: "input.sort" });
    return true;
  };
}

const bindings = [...defaultKeymap, ...searchKeymap, ...foldKeymap];
const mac = /Mac|iPhone|iPad/.test(navigator.platform);

function operation(label: string, run: Command, edit = false) {
  const binding = bindings.find(binding => binding.run === run);
  const key = (mac ? binding?.mac : undefined) ?? binding?.key ?? "";
  const shortcut = key.replace("ArrowUp", "↑").replace("ArrowDown", "↓")
    .replace("Mod", mac ? "⌘" : "Ctrl").replace("Cmd", "⌘").replace("Alt", mac ? "⌥" : "Alt")
    .replace("Shift", mac ? "⇧" : "Shift").replaceAll("-", mac ? "" : "+");
  return { label, run, shortcut, edit };
}

export const operations = [
  operation("Select next occurrence", selectNextOccurrence),
  operation("Select all occurrences", selectSelectionMatches),
  operation("Add cursor above", addCursorAbove),
  operation("Add cursor below", addCursorBelow),
  operation("Select line", selectLine),
  operation("Clear extra cursors or selection", simplifySelection),
  operation("Go to matching bracket", cursorMatchingBracket),
  operation("Move line up", moveLineUp, true),
  operation("Move line down", moveLineDown, true),
  operation("Duplicate line up", copyLineUp, true),
  operation("Duplicate line down", copyLineDown, true),
  operation("Delete line", deleteLine, true),
  operation("Insert blank line", insertBlankLine, true),
  operation("Toggle comment", toggleComment, true),
  operation("Toggle block comment", toggleBlockComment, true),
  operation("Indent lines", indentMore, true),
  operation("Outdent lines", indentLess, true),
  operation("Sort selected lines ascending", sortLines(false), true),
  operation("Sort selected lines descending", sortLines(true), true),
  operation("Trim trailing whitespace", deleteTrailingWhitespace, true),
  operation("Fold region", foldCode),
  operation("Unfold region", unfoldCode),
  operation("Fold all", foldAll),
  operation("Unfold all", unfoldAll),
];
