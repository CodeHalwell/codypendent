import { useEffect, useRef, useState, type KeyboardEvent, type RefObject } from "react";
import type { EditorControl } from "../editorControl.js";
import { canBackUp } from "../useRecovery.js";
import { context, localReplacement } from "./LocalAssistant.js";
import { positionAt } from "./suggestions.js";
import { popupPosition } from "./useIntelligence.js";
import type { Selection } from "./refactor.js";

interface Input {
  path: string;
  value: string;
  repository: string;
  model?: string;
  input: RefObject<EditorControl | null>;
  apply?: (value: string) => void;
  lines: string[];
}

type Suggestion = { source: Selection; text: string; model: string; error?: string };

function keyPart(key: KeyboardEvent, text: string) {
  if (key.metaKey || key.altKey || key.shiftKey) return;
  if (key.ctrlKey && key.key === "ArrowRight") return text.match(/^\s*(?:[\p{L}\p{N}_]+|[^\s\p{L}\p{N}_]+)/u)?.[0];
  if (key.ctrlKey && key.key === "ArrowDown") return text.match(/^\n?[^\n]+\n?/)?.[0];
  if (!key.ctrlKey && key.key === "Tab") return text;
}

function allowed(source: Selection) {
  if (!canBackUp(source.path)) return false;
  const { before, after } = context(source);
  return !/-----BEGIN [A-Z ]*PRIVATE KEY-----|\b(?:bearer\s+\S+|(?:api[_-]?key|password|secret|token)\s*[:=])/i.test(before + after);
}

function matches(input: EditorControl | null, source: Selection) {
  return input?.value === source.value && input.selectionStart === source.from && input.selectionEnd === source.to;
}

async function fetchPrediction(repository: string, model: string, source: Selection): Promise<Suggestion> {
  try {
    const text = await localReplacement(repository, model, source, "complete", "");
    return { source, text, model };
  } catch (error) {
    return { source, text: "", model, error: String(error) };
  }
}

function useRequest({ input, repository, model, path, value }: Input) {
  const [result, show] = useState<Suggestion>();
  const typed = useRef(false);
  const serial = useRef(0);
  const queue = useRef(Promise.resolve());
  const anchor = useRef<Selection | null>(null);
  const clear = () => { serial.current++; typed.current = false; anchor.current = null; show(undefined); };
  const moved = () => {
    if (anchor.current && !matches(input.current, anchor.current)) clear();
  };
  const start = (data: string | null) => {
    clear();
    typed.current = !!model && !!data;
  };
  useEffect(() => {
    show(undefined);
    if (!typed.current || !model) return;
    typed.current = false;
    const area = input.current;
    if (!area || area.selectionStart !== area.selectionEnd) return;
    const source = { path, value, from: area.selectionStart, to: area.selectionEnd };
    if (!matches(area, source) || !allowed(source)) return;
    anchor.current = source;
    const current = ++serial.current;
    const valid = () => serial.current === current && matches(input.current, source);
    const timer = window.setTimeout(() => {
      queue.current = queue.current.then(async () => {
        if (!valid()) return;
        const next = await fetchPrediction(repository, model, source);
        if (valid()) show(next);
      });
    }, 650);
    return () => { window.clearTimeout(timer); serial.current++; };
  }, [input, model, path, repository, value]);
  return { start, clear, result, moved };
}

export function usePrediction(props: Input) {
  const { start, clear, result, moved } = useRequest(props);
  const { model, input, lines, value, apply } = props;
  const current = result && result.model === model && matches(input.current, result.source) ? result : undefined;
  function accept(fragment: string) {
    if (!current || !apply || !matches(input.current, current.source)) return;
    const { from } = current.source;
    const next = value.slice(0, from) + fragment + value.slice(from);
    clear();
    if (new TextEncoder().encode(next).length > 524288) return;
    apply(next);
    requestAnimationFrame(() => {
      if (input.current?.value === next) input.current.setSelectionRange(from + fragment.length, from + fragment.length);
    });
  }
  function key(event: KeyboardEvent) {
    if (!current && event.key === "Escape") clear();
    if (!current || event.nativeEvent.isComposing) return false;
    const fragment = keyPart(event, current.text);
    if (event.key === "Escape") clear();
    else if (fragment) accept(fragment);
    else return false;
    event.preventDefault();
    event.stopPropagation();
    return true;
  }
  const panel = current && <div className="ide-refactor ide-completion" role="status" aria-label="Local prediction"
    style={popupPosition(input.current, positionAt(value, current.source.from), lines)}
    onMouseDown={e => e.preventDefault()}>
    {current.error ? <span>{current.error}</span> : <>
      <pre>{current.text}</pre>
      <footer><small>Tab · Ctrl+→ word · Ctrl+↓ line · Esc</small>
        <button type="button" onClick={() => accept(current.text)}>Accept</button>
      </footer>
    </>}
  </div>;
  return { start, clear, key, panel, moved };
}
