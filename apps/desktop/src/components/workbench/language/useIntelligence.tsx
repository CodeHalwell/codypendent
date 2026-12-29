import type { EditorControl } from "../editorControl.js";
import { useCallback, useEffect, useRef, useState, type KeyboardEvent, type MouseEvent, type RefObject } from "react";
import { ArrowRightToLine, Code2, Info, ListTree, X } from "lucide-react";
import type { Completion, EditMethod, Method, Position, Result, Target } from "./client.js";
import type { Language } from "./useLanguage.js";
import { complete, mousePosition, positionAt, suggestions, visualColumn } from "./suggestions.js";

interface Options {
  language: Language;
  input: RefObject<EditorControl | null>;
  text: string;
  lines: string[];
  edit?: (text: string) => void;
  jump: (target: Target) => void;
}
type Display = { choices?: Completion[]; locations?: Target[]; message?: string };
type Tool = Exclude<Method, "symbols" | "preparerename" | EditMethod>;
type Popup = Display & { index: number; position: Position; caret: number; kind: Tool };
const actions = [
  ["definition", "Go to definition", "F12", ArrowRightToLine],
  ["references", "Find references", "Shift+F12", ListTree],
  ["hover", "Quick info", "Ctrl+I", Info],
  ["completion", "Suggest completions", "Ctrl+Space", Code2],
] as const;

function shortcut(event: KeyboardEvent): Tool | undefined {
  if (event.key === "F12") return event.shiftKey ? "references" : "definition";
  if (event.ctrlKey && event.code === "Space") return "completion";
  if (event.ctrlKey && event.key.toLowerCase() === "i") return "hover";
}

function displayResult(kind: Tool, result: Result[Tool], text: string, caret: number): Display {
  if (typeof result === "string") return { message: result };
  if (kind === "completion") return { choices: suggestions(result as Completion[], text, caret) };
  return { locations: result as Target[] };
}

export function popupPosition(area: EditorControl | null, position: Position, lines: string[]) {
  if (!area) return;
  const { line, character } = position;
  const row = 23;
  const point = area.point?.(position);
  const top = point?.top ?? (7 + line * row - area.scrollTop);
  const x = visualColumn((lines[line] || "").slice(0, character)) * area.offsetLeft / 7;
  const left = Math.max(4, Math.min(point?.left ?? (area.offsetLeft + x - area.scrollLeft), area.clientWidth + area.offsetLeft - 394));
  const above = top > area.clientHeight / 2;
  const space = above ? top : area.clientHeight - top - row;
  return { left, maxHeight: Math.max(64, Math.min(240, space - 5)),
    ...(above ? { bottom: area.clientHeight - top } : { top: Math.max(0, top + row) }) };
}

function Results({ popup, pick, close, options }: {
  popup: Popup; pick: (index: number) => void; close: () => void; options: Options;
}) {
  const labels = popup.choices?.map(entry => [entry.label, entry.detail])
    ?? popup.locations?.map(entry => [entry.path, String(entry.line + 1) + " · " + (entry.character + 1)]);
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    ref.current?.querySelector('[aria-selected="true"]')?.scrollIntoView?.({ block: "nearest" });
  }, [popup.index]);
  return <div className="lsp-result" ref={ref} style={popupPosition(options.input.current, popup.position, options.lines)}
    onMouseDown={event => event.preventDefault()} onKeyDown={event => event.stopPropagation()}>
    {popup.message && <div role="status"><pre>{popup.message}</pre>
      <button type="button" title="Dismiss" aria-label="Dismiss language information" onClick={close}><X size={14}/></button></div>}
    {labels && <div role="listbox" aria-label={popup.choices ? "Suggestions" : "Locations"}>
      {labels.map(([label, detail], i) => <button type="button" role="option" key={i} title={detail || label}
        aria-selected={popup.index === i} onClick={() => pick(i)}><bdi>{label}</bdi><span>{detail}</span></button>)}
    </div>}
  </div>;
}

export function useIntelligence(options: Options) {
  const { language, input, text, edit, jump, lines } = options;
  const { connection } = language;
  const [popup, setPopup] = useState<Popup>();
  const requestId = useRef(0);
  const anchor = useRef<number | null>(null);
  const timer = useRef<number | undefined>(undefined);
  const close = useCallback(() => {
    window.clearTimeout(timer.current);
    requestId.current++;
    anchor.current = null;
    setPopup(undefined);
  }, []);
  useEffect(() => { close(); return close; }, [text, connection, close]);

  async function ask(kind: Tool, automatic = false, point?: Position) {
    const area = input.current;
    if (!area || !connection?.capabilities.includes(kind)) return;
    close();
    const id = requestId.current;
    const caret = area.selectionStart;
    anchor.current = caret;
    const position = point ?? positionAt(text, caret);
    const show = (data: Display) => {
      if (id === requestId.current) setPopup({ ...data, kind, caret, position, index: 0 });
    };
    const none = () => { if (!automatic) show({ message: "No results at this position." }); };
    try {
      const result = await connection.session.request(kind, text, position);
      if (requestId.current !== id || !result?.length) return none();
      const data = displayResult(kind, result, text, caret);
      if (kind === "definition" && data.locations?.length === 1) return jump(data.locations[0]);
      show(data);
    } catch (error) {
      if (!automatic) show({ message: String(error) });
    }
  }

  function pick(index: number) {
    if (!popup) return;
    close();
    if (popup.locations) return jump(popup.locations[index]);
    if (!popup.choices || !edit) return;
    const result = complete(text, popup.caret, popup.choices[index]);
    edit(result.value);
    input.current?.focus();
    requestAnimationFrame(() => input.current?.setSelectionRange(result.caret, result.caret));
  }

  function popupKey(key: string) {
    if (!popup) return false;
    const length = popup.choices?.length || popup.locations?.length || 0;
    if (!length && key !== "Escape") return false;
    switch (key) {
      case "Escape": close(); break;
      case "Enter":
      case "Tab": pick(popup.index); break;
      case "ArrowDown":
      case "ArrowUp": {
        const step = key === "ArrowDown" ? 1 : -1;
        setPopup({ ...popup, index: (popup.index + step + length) % length });
        break;
      }
      default: return false;
    }
    return true;
  }

  function handleKey(event: KeyboardEvent) {
    if (event.nativeEvent.isComposing || !connection) return false;
    const key = shortcut(event);
    if (key && (edit || key !== "completion")) void ask(key);
    else if (!popupKey(event.key)) return false;
    event.preventDefault();
    event.stopPropagation();
    return true;
  }

  function hover(point: Position | undefined, buttons: number) {
    window.clearTimeout(timer.current);
    if (popup?.kind === "hover" && popup.position.line !== point?.line) close();
    if (!point || buttons) return;
    if (popup?.position.line === point.line && popup.position.character === point.character) return;
    timer.current = window.setTimeout(() => void ask("hover", true, point), 490);
  }

  function mouse(event: MouseEvent<HTMLTextAreaElement>) {
    if (!connection || popup?.choices || popup?.locations) return;
    pointAt(mousePosition(event.currentTarget, event.clientX, event.clientY, lines), event);
  }

  function pointAt(point: Position | undefined, event: MouseEvent | globalThis.MouseEvent) {
    if (!connection || popup?.choices || popup?.locations) return;
    if (event.type !== "click") return hover(point, event.buttons);
    if ((event.metaKey || event.ctrlKey) && point) void ask("definition", false, point);
  }

  const lastInput = useRef<string | null>(null);
  useEffect(() => {
    if (!edit || !lastInput.current || !connection?.capabilities.includes("completion")) return;
    const caret = input.current?.selectionStart ?? 0;
    const typed = lastInput.current;
    lastInput.current = null;
    if (typed !== "." && !/[\w$]{2}$/.test(text.slice(0, caret))) return;
    anchor.current = caret;
    timer.current = window.setTimeout(() => void ask("completion", true), 180);
  }, [text]);

  const toolbar = connection && <div className="lsp-actions" role="group" aria-label="Code navigation">
    {actions.map(([kind, name, key, Icon]) => connection.capabilities.includes(kind) && (kind !== "completion" || edit)
      ? <button type="button" key={kind} title={name + " (" + key + ")"} aria-label={name}
          onClick={() => { input.current?.focus(); void ask(kind); }}><Icon size={15}/></button>
      : null)}
  </div>;
  return { toolbar, handleKey, mouse, pointAt, close, lastInput,
    selection: (area: EditorControl) => {
      if (anchor.current !== null && (area.selectionStart !== anchor.current || area.selectionEnd !== anchor.current)) close();
    },
    blur: close,
    leave: () => window.clearTimeout(timer.current),
    results: popup && <Results options={options} popup={popup} close={close} pick={pick} /> };
}
