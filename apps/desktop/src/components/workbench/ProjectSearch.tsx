import { useEffect, useRef, useState } from "react";
import { CaseSensitive, Regex, Replace, Search } from "lucide-react";
import { canCloseWorkbench } from "./editorGuard.js";
import { FileGlyph } from "./FileIcon.js";
import { filesChanged, project } from "./reviewIO.js";
import { Message, Name, type WorkspaceProps } from "./workspace.js";
import "./review.css";

interface Props extends WorkspaceProps { readOnly?: boolean; onOpenFile?: (path: string, line: number) => void }
interface Hit { line: number; start: number; end: number; replacement: string | null }
interface FileResult { path: string; expected: string; text: string | null; hits: Hit[] }
interface Results { count: number; scanned: number; limited: boolean; skipped: number; files: FileResult[] }
const empty = { query: "", replacement: "", replace: false, regex: false, case_sensitive: false, include: "", exclude: "" };
type Form = typeof empty;
interface Edit { path: string; expected: string; text: string }

function HitLabel({ hit, source }: { hit: Hit; source: string }) {
  const { start, end, line, replacement } = hit;
  const prefix = source.slice(Math.max(0, start - 60), start).split("\n").at(-1);
  const suffix = source.slice(end, end + 80).split("\n")[0];
  return <>
    <span>{line}</span>
    <code>{prefix}<mark>{source.slice(start, end) || "∅"}</mark>
      {replacement !== null && <> → <ins>{replacement || "∅"}</ins></>}{suffix}
    </code>
  </>;
}

function Matches({ file, open, selected, toggle }: {
  file: FileResult; open: Props["onOpenFile"]; selected: boolean; toggle: () => void;
}) {
  return <section className="project-matches">
    <header>
      {file.text !== null && <input type="checkbox" aria-label={"Replace in " + file.path}
        checked={selected} disabled={file.text === file.expected} onChange={toggle} />}
      <FileGlyph path={file.path} /><Name path={file.path} /><span>{file.hits.length}</span>
    </header>
    {file.hits.map(hit => <button type="button" key={hit.start} disabled={!open}
      title={"Open " + file.path + " at line " + hit.line}
      onClick={() => open?.(file.path, hit.line)}>
      <HitLabel hit={hit} source={file.expected} />
    </button>)}
  </section>;
}

function Inputs({ form, update, disabled, active, readOnly }: {
  form: Form; update: (change: Partial<Form>) => void; disabled: boolean; active: boolean; readOnly?: boolean;
}) {
  const search = useRef<HTMLInputElement>(null);
  useEffect(() => { if (active) search.current?.focus(); }, [active]);
  return <fieldset disabled={disabled}>
    <div className="project-query">
      <Search size={15} />
      <input ref={search} required value={form.query} aria-label="Find in files" placeholder="Find in files"
        onChange={e => update({ query: e.target.value })} />
      {([["case_sensitive", "Match case", CaseSensitive], ["regex", "Regular expression", Regex],
        ["replace", "Show replacement", Replace]] as const).filter(([key]) => !readOnly || key !== "replace").map(([key, label, Icon]) =>
        <button key={key} type="button" aria-label={label} title={label} aria-pressed={form[key]}
          onClick={() => update({ [key]: !form[key] })}><Icon size={17} /></button>)}
    </div>
    {form.replace && <input aria-label="Replace with" placeholder={form.regex ? "Replace with · $1 for a capture" : "Replace with (empty removes matches)"}
      value={form.replacement} onChange={e => update({ replacement: e.target.value })} />}
    <div className="project-filters">
      <input aria-label="Include files" value={form.include} placeholder="Include · *.ts, *.rs" onChange={e => update({ include: e.target.value })} />
      <input aria-label="Exclude files" value={form.exclude} placeholder="Exclude · **/tests/**" onChange={e => update({ exclude: e.target.value })} />
      <button type="submit" disabled={!form.query}>{form.replace ? "Preview" : "Search"}</button>
    </div>
  </fieldset>;
}

function candidates(files: FileResult[], excluded: Set<string>): Edit[] {
  return files.flatMap(({ path, expected, text }) =>
    text === null || text === expected || excluded.has(path) ? [] : [{ path, text, expected }]);
}

function SearchPanel({ repository, active, onOpenFile, readOnly }: Props & { repository: string }) {
  const [form, setForm] = useState(empty);
  const [results, setResults] = useState<Results>();
  const [excluded, setExcluded] = useState(new Set<string>());
  const [busy, setBusy] = useState("");
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [confirm, setConfirm] = useState(false);
  const [undo, setUndo] = useState<Edit[]>([]);
  const edits = readOnly ? [] : candidates(results?.files ?? [], excluded);
  const update = (change: Partial<Form>) => {
    setForm(old => ({ ...old, ...change }));
    setResults(undefined); setConfirm(false); setError(""); setNotice("");
  };
  const toggle = (path: string) => {
    const next = new Set(excluded);
    if (next.has(path)) next.delete(path); else next.add(path);
    setExcluded(next); setConfirm(false);
  };
  const search = async () => {
    if (busy || !form.query) return;
    update({}); setBusy("Searching…"); setExcluded(new Set());
    const { replace, replacement, ...criteria } = form;
    const query = { ...criteria, replacement: replace ? replacement : null };
    try { setResults(await project<Results>(repository, "workspace_search", { query })); }
    catch (error) { setError(String(error)); }
    finally { setBusy(""); }
  };
  const save = async (files: Edit[], reverse = false) => {
    if (!canCloseWorkbench()) { setError("Finish editing the open file before replacing."); return; }
    setBusy(reverse ? "Undoing…" : "Replacing…"); setError(""); setConfirm(false);
    try {
      await project(repository, "workspace_save_batch", { files });
      setUndo(reverse ? [] : files.map(({ path, expected, text }) => ({ path, expected: text, text: expected })));
      setResults(undefined);
      setNotice((reverse ? "Restored " : "Updated ") + files.length + (files.length === 1 ? " file." : " files."));
      filesChanged(repository);
    } catch (error) { setError(String(error)); }
    finally { setBusy(""); }
  };
  return <div className="project-search">
    <form onSubmit={e => { e.preventDefault(); void search(); }}>
      <Inputs form={form} active={active} readOnly={readOnly} disabled={!!busy} update={update} />
    </form>
    <div className="wb-scroll" aria-busy={!!busy}>
      {error && <Message error>{error}</Message>}
      {(busy || notice) && <Message>{busy || notice}</Message>}
      {undo.length > 0 && <div className="wb-actions-row"><button type="button" disabled={!!busy}
        onClick={() => void save(undo, true)}>Undo last replacement</button></div>}
      {results ? <>
        <div className="wb-actions-row">
          <span role="status">{results.count} matches in {results.files.length} files · {results.scanned} searched · {results.skipped} skipped</span>
          {edits.length > 0 && !results.limited && <ReplaceAction
            count={edits.length} confirm={confirm} disabled={!!busy} setConfirm={setConfirm} apply={() => void save(edits)} />}
        </div>
        {results.limited && <Message>Showing partial results. Narrow the search before replacing.</Message>}
        {results.files.map(file => <Matches key={file.path} file={file} open={onOpenFile}
          selected={file.text !== file.expected && !excluded.has(file.path)} toggle={() => toggle(file.path)} />)}
      </> : !busy && <Message>Search UTF-8 files up to 512 KB. Ignored files and links are skipped. Separate glob filters with commas.</Message>}
    </div>
  </div>;
}

function ReplaceAction({ count, disabled, confirm, setConfirm, apply }: {
  count: number; disabled: boolean; confirm: boolean; setConfirm: (v: boolean) => void; apply: () => void;
}) {
  if (!confirm) return <button type="button" disabled={disabled} onClick={() => setConfirm(true)}>
    Replace in {count} {count === 1 ? "file" : "files"}…
  </button>;
  return <>
    <button type="button" onClick={() => setConfirm(false)}>Cancel</button>
    <button type="button" className="wb-discard" disabled={disabled} onClick={apply}>Confirm replacement</button>
  </>;
}

export function ProjectSearch({ repository, ...props }: Props) {
  return <section className="wb-workspace" aria-label="Project search">
    {repository ? <SearchPanel key={JSON.stringify([repository, props.readOnly])} repository={repository} {...props} />
      : <Message>Choose a repository to search.</Message>}
  </section>;
}
