import type { Command } from "@codemirror/view";
import type { Position } from "./language/client.js";

export type EditorControl = Pick<HTMLTextAreaElement,
  "value" | "selectionStart" | "selectionEnd" | "selectionDirection" | "focus" | "setSelectionRange" |
  "clientWidth" | "clientHeight" | "scrollTop" | "scrollLeft" | "offsetLeft"> & {
    execute?: (command: Command) => boolean;
    selectionCount?: number;
    point?: (position: Position) => { top: number; left: number } | null;
  };
