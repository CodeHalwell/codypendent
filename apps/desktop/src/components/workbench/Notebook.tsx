import { useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ArrowDown, ArrowUp, Play, Plus, Trash2 } from "lucide-react";
import { renderMarkdown } from "../../markdown.js";
import { requirePageKey } from "./pageKey.js";
import {
  addCell, applyOutput, changeSource, cleared, code, language, notebookText, text,
  type Document, type Cell, type Executed,
} from "./notebookDocument.js";
import "./notebook.css";
export { validNotebook } from "./notebookDocument.js";

interface Props {
  value: string; path: string; repository: string; linked?: boolean;
  onChange?: (value: string) => void; onSave?: () => void;
}
interface Run { cells: Executed[]; failed: boolean }
interface Output {
  output_type?: string;
  traceback?: unknown;
  evalue?: string;
  text?: unknown;
  data?: Record<string, unknown>;
}

function CellOutput({ output }: { output: Output }) {
  if (!output) return null;
  if (output.output_type === "error") {
    const trace = Array.isArray(output.traceback) ? output.traceback.join("\n") : text(output.evalue);
    return <pre className="nb-error">{trace.replace(/\x1b\[[0-9;]*[A-Za-z]/g, "")}</pre>;
  }
  const image = text(output.data?.["image/png"]).replace(/\s+/g, "");
  if (/^iVBORw0KGgo[A-Za-z0-9+/]+=*$/.test(image))
    return <img alt="Notebook plot" src={"data:image/png;base64," + image}/>;
  const content = text(output.text) || text(output.data?.["text/plain"]);
  return <pre>{content || "No text or PNG preview."}</pre>;
}

function CellBody({ cell, index, change }: { cell: Cell; index: number; change?: (source: string) => void }) {
  const [edit, set] = useState(false);
  const source = text(cell.source);
  const markdown = cell.cell_type === "markdown";
  const preview = markdown && (!edit || !change);
  return <>
    {change && markdown && <button type="button" onClick={() => set(!edit)}>{edit ? "Preview Markdown" : "Edit Markdown"}</button>}
    {preview ? <div className="nb-markdown">{source ? renderMarkdown(source) : "Empty Markdown cell"}</div>
      : !change ? <pre>{source}</pre>
      : <textarea aria-label={"Source for cell " + (index + 1)} rows={Math.min(20, Math.max(2, source.split("\n").length))}
        autoCapitalize="off" spellCheck={false} autoCorrect="off" value={source}
        onChange={e => change(e.target.value)}/>}
  </>;
}

interface CellProps {
  cell: Cell; i: number; size: number; run?: Executed; stale: boolean;
  execute?: (index: number) => void;
  update?: (index: number, edit: "delete" | "up" | "down" | "code" | "markdown" | Cell) => void;
}

function CellView({ cell, i, size, run, stale, execute, update }: CellProps) {
  const [remove, confirm] = useState(false);
  const outputs = run?.outputs ?? cell.outputs;
  const count = run?.execution_count ?? cell.execution_count;
  return <article className="nb-cell" aria-label={"Cell " + (i + 1)}>
    <div className="nb-row">
      <strong>{i + 1} · {cell.cell_type} {cell.cell_type === "code" && "[" + (typeof count === "number" ? count : " ") + "]"}</strong>
      {execute && cell.cell_type === "code" && <button type="button" disabled={!text(cell.source).trim()} onClick={() => execute(i)}>
        <Play size={12}/>Run through here
      </button>}
      {update && <>
        <button type="button" aria-label="Move up" disabled={!i} onClick={() => update(i, "up")}><ArrowUp size={13}/></button>
        <button type="button" aria-label="Move down" disabled={i + 1 === size} onClick={() => update(i, "down")}><ArrowDown size={13}/></button>
        <button type="button" aria-label="Delete cell" onClick={() => confirm(true)}><Trash2 size={13}/></button>
        {remove && <>
          <button type="button" onClick={() => confirm(false)}>Keep</button>
          <button type="button" onClick={() => { confirm(false); update(i, "delete"); }}>Confirm delete</button>
        </>}
      </>}
    </div>
    <CellBody cell={cell} index={i} change={update ? source => update(i, changeSource(cell, source)) : undefined}/>
    {Array.isArray(outputs) && outputs.length > 0 && <div className="nb-output">
      <small>{run ? "Current run" : stale ? "Saved output · not run" : "Saved output"}</small>
      {outputs.slice(0, 500).map((item, n) => <CellOutput key={n} output={item as Output}/>)}
      {outputs.length > 500 && <small>Showing the first 500 outputs.</small>}
    </div>}
    {update && <div className="nb-row nb-insert">
      <button type="button" onClick={() => update(i, "code")}><Plus size={12}/>Code</button>
      <button type="button" onClick={() => update(i, "markdown")}><Plus size={12}/>Markdown</button>
    </div>}
  </article>;
}

interface Review { end: number; value: string }
function useKernel({ path, value, repository }: Props) {
  const [pending, review] = useState<Review>();
  const [result, set] = useState<{ value: string; output: Run }>();
  const [busy, wait] = useState(false);
  const [error, fail] = useState("");
  const sequence = useRef(0);
  function reset() {
    sequence.current++;
    set(undefined);
    review(undefined);
    fail("");
  }
  async function execute() {
    if (!pending || pending.value !== value || busy) return;
    const end = pending.end;
    reset();
    const id = sequence.current;
    wait(true);
    try {
      const output = await invoke<Run>("run_notebook", { pageKey: requirePageKey(), repository, path, document: value, end });
      if (id === sequence.current) set({ value, output });
    } catch (error) { fail(String(error)); }
    finally { wait(false); }
  }
  const output = result?.value === value ? result.output : undefined;
  const runs = new Map(output?.cells.map(cell => [cell.index, cell]));
  const request = (end: number) => { review({ end, value }); fail(""); };
  return { busy, error, fail, reset, pending, request, review, execute, output, runs };
}

function Approval({ doc, kernel, value }: { doc: Document; kernel: ReturnType<typeof useKernel>; value: string }) {
  const { pending, review, execute } = kernel;
  if (!pending) return null;
  const cells = code(doc, pending.end);
  const changed = pending.value !== value;
  return <div className="nb-review">
    <strong>Run {cells.length} code {cells.length === 1 ? "cell" : "cells"} in a fresh Python kernel?</strong>
    <p>Uses local Python 3, jupyter_client and ipykernel in a temporary folder. Code runs as your user with access to local files and the network. Only run trusted cells.</p>
    {changed ? <p role="alert">Notebook changed. Cancel and review again.</p> :
      <div className="nb-reviewed">{cells.map(({ cell, index }) => <div key={index}>
        <small>Cell {index + 1}</small><pre>{text(cell.source)}</pre>
      </div>)}</div>}
    <div className="nb-row">
      <button type="button" onClick={() => review(undefined)}>Cancel run</button>
      <button type="button" disabled={changed || !cells.length || cells.length > 100} onClick={execute}>Run in Python</button>
    </div>
    {cells.length > 100 && <p role="alert">Choose up to 100 code cells.</p>}
  </div>;
}

function useDocument(props: Props, doc: Document, kernel: ReturnType<typeof useKernel>) {
  function replace(cells: Cell[]) {
    if (!props.onChange || kernel.busy) return;
    try {
      const next = notebookText(doc, cells, props.value);
      kernel.reset();
      props.onChange(next);
    } catch (error) { kernel.fail(String(error)); }
  }
  const update: NonNullable<CellProps["update"]> = (i, action) => {
    const cells = doc.cells.slice();
    if (typeof action === "object") cells[i] = action;
    else if (action === "delete") cells.splice(i, 1);
    else if (action === "code" || action === "markdown") return replace(addCell(i, doc, action));
    else {
      const next = action === "up" ? i - 1 : i + 1;
      [cells[i], cells[next]] = [cells[next], cells[i]];
    }
    replace(cells);
  };
  return { replace, update };
}

function Notice({ kernel, reason }: { kernel: ReturnType<typeof useKernel>; reason?: string }) {
  return <>
    {reason && <p>{reason}</p>}
    {kernel.busy && <p role="status">Running locally… The kernel stops after this run.</p>}
    {kernel.error && <p role="alert">{kernel.error}</p>}
    {kernel.output && <p role="status">{kernel.output.failed ? "Stopped on error" : "Run complete"} · {kernel.runs.size} executed</p>}
  </>;
}

export function Notebook(props: Props) {
  const { path, value, onSave, onChange, linked } = props;
  const doc: Document = useMemo(() => JSON.parse(value), [value]);
  const kernel = useKernel(props);
  const { update, replace } = useDocument(props, doc, kernel);
  const reason = linked ? "Run notebooks from the primary checkout." : language(doc) ? "Only Python kernels are supported." : undefined;
  const review = useRef<HTMLDivElement>(null);
  function request(index: number) {
    kernel.request(index);
    review.current?.scrollIntoView?.({ block: "nearest" });
  }
  const available = !kernel.busy && !kernel.pending;
  const editing = available && !!onChange;
  return <section className="notebook" aria-label="Jupyter notebook" onKeyDown={event => {
    if (editing && onSave && (event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "s") {
      event.preventDefault();
      event.stopPropagation();
      onSave();
    }
  }}>
    <div className="nb-row">
      <strong>{doc.cells.length} cells</strong>
      {!reason && <button type="button" disabled={!available || !code(doc, doc.cells.length - 1).length}
        onClick={() => request(doc.cells.length - 1)}><Play size={13}/>Run all</button>}
      {editing && <button type="button" onClick={() => replace(doc.cells.map(cleared))}>Clear outputs</button>}
      {editing && kernel.output && <button type="button" onClick={() => replace(applyOutput(doc, kernel.runs))}>Keep outputs in draft</button>}
    </div>
    <div ref={review}><Notice kernel={kernel} reason={reason}/><Approval doc={doc} kernel={kernel} value={value}/></div>
    {editing && !doc.cells.length && <button type="button" onClick={() => update(-1, "code")}>Add code cell</button>}
    {doc.cells.map((cell, i) => <CellView key={path + "-" + (cell.id ?? i)} i={i} cell={cell} size={doc.cells.length}
      run={kernel.runs.get(i)} stale={!!kernel.output} execute={!reason && available ? request : undefined}
      update={editing ? update : undefined}/>)}
  </section>;
}
