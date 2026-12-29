import { attach } from "../ContextShelf.js";
import { Blame, Credit } from "./Chronicle.js";
import { useEditorCommands } from "./EditorCommands.js";
import { AdvancedEditor } from "./AdvancedEditor.js";
import type { useEditorPreferences } from "./useEditorPreferences.js";
import { usePrediction } from "./language/usePrediction.js";
import { useEditorActions } from "./language/EditorActions.js";
import type { useProjectEdits } from "./language/useProjectEdits.js";
import type { TranscriptItem } from "../../types.js";
import type { EditorControl } from "./editorControl.js";
import { useLayoutEffect, useMemo, useState, type KeyboardEvent, type ReactNode, type RefObject } from "react";
import { ChevronRight, MessageSquarePlus } from "lucide-react";
import { FileGlyph, FolderGlyph } from "./FileIcon.js";
import type { Language } from "./language/useLanguage.js";
import type { Problem, Target } from "./language/client.js";
import { useEditorSearch } from "./EditorSearch.js";
import { offsetAt } from "./language/suggestions.js";
import { useIntelligence } from "./language/useIntelligence.js";
import "./ideCode.css";

export interface FileProblems {
  path: string;
  items: Problem[];
  reveal: (item: Problem) => void;
}

export interface IDEOptions {
  onNewChat?: () => void;
  newChatDisabled?: boolean;
  transcript?: readonly TranscriptItem[];
  sessionId?: string | null;
  onProblems?: (issues?: FileProblems) => void;
  showProblems?: () => void;
  explorer: boolean;
  onToggleExplorer: () => void;
  onAsk: (text: string) => void;
  onLocation: (location: string) => void;
}

export interface CodeOptions extends IDEOptions {
  input: RefObject<EditorControl | null>;
  repository: string;
  edits: ReturnType<typeof useProjectEdits>;
  settings: ReturnType<typeof useEditorPreferences>;
  bookmarks?: ReadonlySet<number>;
  secondary?: boolean;
  linked?: boolean;
  active?: boolean;
  browse?: (query: string) => void;
  recovery?: import("./useRecovery.js").Recovery;
  language: Language;
  jump: (target: Target) => void;
  onText: Language["onText"];
}

const languages: Record<string, string> = {
  tsx: "TypeScript JSX", ts: "TypeScript", jsx: "JavaScript JSX", js: "JavaScript", mjs: "JavaScript",
  json: "JSON", css: "CSS", html: "HTML", md: "Markdown", rs: "Rust", py: "Python", sh: "Shell",
  go: "Go", java: "Java", c: "C", cpp: "C++", toml: "TOML", yml: "YAML", yaml: "YAML", sql: "SQL",
};
const extension = (path: string) => path.split(".").pop()?.toLowerCase() ?? "";

// One line at a time. Render untrusted source as React text, including HTML and JSX.
const tokens = /\/\/.*|"(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*'|`[^`]*`|\b\w+\b/g;
const keywords = new Set(("async await break case class const continue def default else enum export false fn for from function if with pass elif self raise lambda yield except finally " +
  "impl import in interface let match mod mut new null pub return static struct switch this throw true try type undefined use var while").split(" "));

const hashTokens = /#.*|"(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*'|\b\w+\b/g;
function tokenKind(word: string, next: string) {
  if (word.startsWith("//") || word.startsWith("#")) return "comment";
  if (/^['"`]/.test(word)) return "literal";
  if (keywords.has(word)) return "keyword";
  if (/^[A-Z0-9]/.test(word)) return "type";
  return next === "(" ? "call" : null;
}

function paint(line: string, hash: boolean) {
  if (line.length > 2_000) return line;
  const output: ReactNode[] = [];
  let cursor = 0;
  for (const token of line.matchAll(hash ? hashTokens : tokens)) {
    const word = token[0];
    const end = token.index + word.length;
    const kind = tokenKind(word, line[end]);
    if (kind) {
      output.push(line.slice(cursor, token.index), <span key={token.index} className={"ide-" + kind}>{word}</span>);
      cursor = end;
    }
  }
  output.push(line.slice(cursor));
  return output;
}

const lineHeight = 23;
export function jumpToLine(input: EditorControl, line: number, character = 0) {
  const offset = offsetAt(input.value, { line, character });
  input.focus();
  input.setSelectionRange(offset, offset);
  if (input.point) return;
  if (input instanceof HTMLTextAreaElement) input.dispatchEvent(new Event("select"));
  input.scrollTop = Math.max(0, (line - 2) * lineHeight);
  input.scrollLeft = Math.max(0, (character - 12) * input.offsetLeft / 7);
}

interface CodeProps {
  ide: CodeOptions;
  path: string;
  text: string;
  actions: ReactNode;
  previewPane?: ReactNode;
  onChange?: (value: string) => void;
  onDraft?: (value: string) => void;
  onHistory?: () => void;
  dirty?: boolean;
  onSave?: () => void;
  saving?: boolean;
  truncated?: boolean;
}

function Ask({ path, start, selected, onAsk }: { path: string; start: number; selected: string; onAsk: IDEOptions["onAsk"] }) {
  const reference = describe(path, start, selected);
  const tooLong = selected.length > 16384;
  return <><button type="button" className="ide-send-code" onMouseDown={e=>e.preventDefault()}
    onClick={()=>attach({kind:"Code",source:reference,path,line:start,text:selected})}>+ Attach</button><button type="button" className="ide-send-code" disabled={tooLong}
    title={tooLong ? "Select up to 16,384 characters" : "Add " + reference + " to the chat draft"}
    onClick={() => onAsk(reference + "\n" + selected.split("\n").map(line => "> " + line).join("\n"))}>
    <MessageSquarePlus size={14} />{tooLong ? "Selection too long" : "Ask agent"}
  </button></>;
}

function Trail({ path, browse }: { path: string; browse?: CodeOptions["browse"] }) {
  return <span className="ide-trail" title={path}>
    {path.split("/").map((part, index, parts) => <span key={index}>
      {index ? <ChevronRight size={13} /> : null}
      {index === parts.length - 1 ? <FileGlyph path={path} size={15} />
        : <FolderGlyph path={parts.slice(0, index + 1).join("/")} expanded size={15} />}
      {browse && index < parts.length - 1
        ? <button type="button" aria-label={"Browse " + part} onClick={() => browse(parts.slice(0, index + 1).join("/") + "/")}><bdi>{part}</bdi></button>
        : <bdi>{part}</bdi>}
    </span>)}
  </span>;
}

function FileIssues({ ide }: { ide: CodeOptions }) {
  const count = ide.language.problems.length;
  if (!count || !ide.showProblems) return null;
  return <button type="button" className="lsp-issues" aria-label="Show file problems" onClick={ide.showProblems}>
    {count} {count === 1 ? "issue" : "issues"}
  </button>;
}

function describe(path: string, start: number, text: string) {
  const end = start + text.replace(/\n$/, "").split("\n").length - 1;
  return path + ":" + start + (end !== start ? "–" + end : "");
}

export function IdeCode({ ide, path, text, actions, previewPane, onChange, onDraft, onHistory, onSave, saving, truncated, dirty }: CodeProps) {
  const { input, onLocation, onText } = ide;
  const { options, update, pinned } = ide.settings;
  const value = useMemo(() => text.replace(/\r\n?/g, "\n"), [text]);
  const lines = useMemo(() => value.split("\n"), [value]);
  const search = useEditorSearch(input, value, lineHeight);
  const assist = useIntelligence({ input, text: value, lines, edit: saving ? undefined : onChange,
    language: ide.language, jump: ide.jump });
  const problems = useMemo(() => {
    const rows = new Map<number, number>();
    for (const problem of ide.language.problems) rows.set(problem.line, Math.min(rows.get(problem.line) ?? 4, problem.severity));
    return rows;
  }, [ide.language.problems]);
  const [scroll, setScroll] = useState({ x: 0, y: 0, rows: 50 });
  const [range, setRange] = useState({ start: 0, end: 0, caret: 0, count: 1 });
  const [blame, setBlame] = useState(false);
  const active = value.slice(0, range.caret).split("\n");
  const column = (active.at(-1)?.length ?? 0) + 1;
  const language = languages[extension(path)] ?? ide.language.server?.languageId ?? "Plain text";
  const hash = /^(python|shell|ruby|yaml|toml|r|shellscript)$/i.test(language);
  const first = Math.max(0, Math.floor(scroll.y / lineHeight) - 2);
  const selected = value.slice(range.start, range.end);
  const start = value.slice(0, range.start).split("\n").length;
  function updateSelection(area: EditorControl) {
    const { selectionStart: start, selectionEnd: end } = area;
    setRange({ start, end, count: area.selectionCount ?? 1, caret: area.selectionDirection === "backward" ? start : end });
  }
  const tools = useEditorActions({ ide, options, update, disabled: !!truncated || !!saving, dirty: !!dirty,
    selection: { path, value, from: range.start, to: range.end }, apply: (onDraft ?? onChange)! });
  const label = (onChange ? "Edit " : "Read-only preview of ") + path;
  const editing = !!onChange && !saving;
  const commands = useEditorCommands(input, ide.settings, editing);
  function predictionModel() {
    if (!editing || !ide.active || tools.panel || tools.completion || assist.results) return;
    return options.predict;
  }
  const prediction = usePrediction({
    input, value, lines, path, apply: onDraft, repository: ide.repository, model: predictionModel(),
  });
  function typed(data: string | null) {
    assist.lastInput.current = data;
    prediction.start(data);
  }
  function blur() {
    assist.blur();
    prediction.clear();
  }
  function onKey(event: KeyboardEvent) {
    if (commands.key(event) || tools.key(event) || search.key(event)) { assist.close(); return; }
    if (assist.handleKey(event) || !onChange || prediction.key(event)) return;
    if (!options.advanced) event.stopPropagation();
    if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "s") {
      event.preventDefault();
      event.stopPropagation();
      onSave?.();
    }
  }
  function onSelection(area: EditorControl) {
    updateSelection(area);
    assist.selection(area);
    prediction.moved();
  }
  useLayoutEffect(() => {
    if (input.current) updateSelection(input.current);
    onText(value, truncated);
    return () => onText();
  }, [input, value, onText, truncated]);
  useLayoutEffect(() => {
    const prefix = range.count > 1 ? range.count + " selections   ·   " : "";
    onLocation(prefix + "Ln " + active.length + ", Col " + column + "   ·   UTF-8   ·   " + language);
    return () => onLocation("");
  }, [onLocation, active.length, column, language, range.count]);
  useLayoutEffect(() => {
    const area = input.current;
    if (!(area instanceof HTMLTextAreaElement)) return;
    const resize = () => setScroll(prev => ({ ...prev, rows: Math.ceil(area.clientHeight / lineHeight) + 5 }));
    // Programmatic jumps do not always produce React's synthetic onSelect.
    const sync = () => updateSelection(area);
    area.addEventListener("select", sync);
    const observer = typeof ResizeObserver === "undefined" ? undefined : new ResizeObserver(resize);
    observer?.observe(area);
    return () => { observer?.disconnect(); area.removeEventListener("select", sync); };
  }, [input, options.advanced]);

  return <>
    <div className="ide-breadcrumbs">
      <Trail path={path} browse={ide.browse}/>
      {selected && <Ask path={path} start={start} selected={selected} onAsk={ide.onAsk}/>}
      {!selected && assist.toolbar}
      <FileIssues ide={ide}/>
      {onHistory && <Blame enabled={blame} toggle={() => setBlame(!blame)} onHistory={onHistory} />}
      {commands.toolbar}
      {tools.toolbar}
      {actions}
    </div>
    {tools.panel}
    <div className="editor-content">
    <div className="ide-source" style={{ "--ide-source-line": lineHeight + "px" } as React.CSSProperties}>
      {blame && onHistory && <Credit key={active.length} repository={ide.repository} path={path} line={active.length}
        length={lines[active.length - 1]?.length ?? 0} input={input} />}
      {options.advanced ? <AdvancedEditor control={input} path={path} value={value} options={pinned ? { ...options, split: false } : options}
        label={label} problems={problems} bookmarks={ide.bookmarks} readOnly={!editing} onChange={onChange} onKey={onKey}
        onSelection={onSelection} lsp={!!ide.language.connection} onPoint={assist.pointAt}
        onBlur={blur} onLeave={assist.leave} onType={typed}/> : <>
      <div className="ide-paint" aria-hidden style={{ transform: "translateY(" + (first * lineHeight - scroll.y) + "px)" }}>
        {lines.slice(first, first + scroll.rows).map((line, j) => <div key={first + j}
          className="ide-source-row" data-current={first + j + 1 === active.length}>
          <span className="ide-line-number" data-bookmarked={ide.bookmarks?.has(first + j)} data-problem={problems.get(first + j)}>{first + j + 1}</span>
          <span className="ide-line-text" style={{ transform: "translateX(" + -scroll.x + "px)" }}>
            {language === "Plain text" ? line : paint(line, hash)}
          </span>
        </div>)}
      </div>
      <textarea ref={input as RefObject<HTMLTextAreaElement | null>} autoFocus={!!onChange} aria-label={label}
        readOnly={!editing} spellCheck={false} autoComplete="off" autoCorrect="off" autoCapitalize="none"
        wrap="off" value={value}
        onSelect={event => onSelection(event.currentTarget)}
        onMouseMove={assist.mouse} onMouseLeave={assist.leave} onClick={assist.mouse} onBlur={blur}
        onChange={event => {
          const native = event.nativeEvent as InputEvent;
          typed(native.isComposing ? null : native.data);
          onChange?.(event.target.value);
        }}
        onScroll={event => {
          assist.close();
          const { scrollLeft: x, scrollTop: y } = event.currentTarget;
          setScroll(prev => ({ ...prev, x, y }));
        }}
        onKeyDown={onKey} />
      </>}
      {search.panel}
      {assist.results}
      {tools.completion}
      {prediction.panel}
    </div>
    {previewPane}
    </div>
  </>;
}
