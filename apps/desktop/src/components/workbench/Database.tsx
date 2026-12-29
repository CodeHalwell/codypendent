import { useEffect, useId, useState, useRef } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Database as DatabaseIcon, FlaskConical, LockKeyhole, Play, RefreshCw, Table2 } from "lucide-react";
import type { ToolProps } from "./developerTools.js";
import { CopyText, runShortcut, useDataCommand } from "./DataTools.js";
import { ServerCatalogue } from "./Resources.js";
import { requirePageKey } from "./pageKey.js";

interface Grid { columns: string[]; rows: (string | null)[][] }
interface Results { sets: Grid[]; truncated: boolean; millis: number }
interface Index { paths: string[]; limited: boolean; skipped: number }
type Source = Pick<ToolProps, "repository"> & { path: string };

const schemaSql = "SELECT type, name, sql FROM sqlite_schema WHERE type IN ('table', 'view') AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' ORDER BY type, name";
const exampleSql = `CREATE TABLE tasks (name TEXT, done INTEGER);
INSERT INTO tasks VALUES ('Design', 1), ('Build', 0);
SELECT * FROM tasks ORDER BY name;`;

function useDatabases(repository: string | null, active: boolean) {
  const [revision, update] = useState(0);
  const [index, set] = useState<{ files?: string[]; error?: string; partial?: boolean }>({});
  useEffect(() => {
    if (!repository || !active) return;
    let current = true;
    async function scan() {
      set({});
      try {
        const data = await invoke<Index>("workspace_file_index", { pageKey: requirePageKey(), repository });
        const files = data.paths.filter(path => /\.(db|sqlite|sqlite3|db3)$/i.test(path)).sort();
        if (current) set({ files, partial: data.limited || data.skipped > 0 });
      } catch (error) {
        if (current) set({ error: String(error) });
      }
    }
    if (window.__CODY_WORKBENCH_PAGE__) void scan();
    else window.addEventListener("cody-workbench-ready", scan, { once: true });
    return () => { current = false; window.removeEventListener("cody-workbench-ready", scan); };
  }, [active, repository, revision]);
  return { ...index, refresh: () => update(value => value + 1) };
}

function compare(left: string | null, right: string | null) {
  if (left === right) return 0;
  if (left === null) return -1;
  if (right === null) return 1;
  if (left.trim() && right.trim() && Number.isFinite(Number(left)) && Number.isFinite(Number(right)))
    return Number(left) - Number(right);
  return left.localeCompare(right, undefined, { numeric: true });
}

function ResultTable({ grid }: { grid: Grid }) {
  const [order, sort] = useState<{ column: number; direction: number }>();
  const [filter, search] = useState("");
  const needle = filter.toLowerCase();
  const rows = grid.rows.filter(row => !needle || row.some(v => (v ?? "NULL").toLowerCase().includes(needle)));
  if (order) rows.sort((a, b) => order.direction * compare(a[order.column], b[order.column]));
  function reorder(column: number) {
    if (order?.column !== column) sort({ column, direction: 1 });
    else sort(order.direction === 1 ? { column, direction: -1 } : undefined);
  }
  const tsv = [grid.columns, ...rows].map(row => row.map(v => v ?? "NULL").join("\t")).join("\n");
  return <div className="data-grid">
    <div className="data-row">
      <small>{rows.length} {rows.length === 1 ? "row" : "rows"}</small>
      <input type="search" aria-label="Filter result rows" placeholder="Filter rows" value={filter} onChange={event => search(event.target.value)} />
      <CopyText text={tsv}/>
    </div>
    <div className="data-scroll" tabIndex={0}>
      <table aria-label="Query results">
        <thead><tr>{grid.columns.map((name, i) => <th key={i}
          aria-sort={order?.column !== i ? "none" : order.direction === 1 ? "ascending" : "descending"}>
          <button type="button" onClick={() => reorder(i)}>{name}{order?.column === i && (order.direction === 1 ? " ↑" : " ↓")}</button>
        </th>)}</tr></thead>
        <tbody>{rows.map((row, i) => <tr key={i}>{row.map((cell, j) =>
          <td key={j} title={cell ?? "NULL"}>{cell ?? <i>NULL</i>}</td>)}</tr>)}</tbody>
      </table>
    </div>
  </div>;
}

function Schema({ repository, path, preview, busy }: Source & { preview: (name: string) => void; busy: boolean }) {
  const { data, error, run, pending } = useDataCommand<Results>("database_query");
  const load = () => run({ repository, path, query: schemaSql });
  useEffect(() => { void load(); }, [repository, path]);
  const objects = data?.sets[0]?.rows;
  return <aside aria-label="Database schema" className="data-schema">
    <div className="data-row"><strong>Schema</strong>
      <button type="button" aria-label="Reload schema" disabled={pending} onClick={load}><RefreshCw size={13}/></button>
    </div>
    {pending && <p role="status">Reading schema…</p>}
    {error && <p role="alert">{error}</p>}
    {data && !objects?.length && <p>No tables or views.</p>}
    {objects?.map(([type, name, ddl]) => name && <div key={name} className="data-object">
      <button type="button" disabled={busy} title={"Preview " + name} onClick={() => preview(name)}>
        <Table2 size={13}/><bdi>{name}</bdi><small>{type}</small>
      </button>
      <details><summary>Definition</summary><pre>{ddl}</pre></details>
    </div>)}
    {data?.truncated && <p>Schema limited to 200 objects or 1 MiB.</p>}
  </aside>;
}

function QueryActions({ area, query, run, history, edit, pending }: {
  area: React.RefObject<HTMLTextAreaElement | null>; query: string; run: (sql: string) => void;
  history: string[]; edit: (sql: string) => void; pending: boolean;
}) {
  const [error, fail] = useState("");
  function execute(plan: boolean) {
    const control = area.current;
    const selected = control?.value.slice(control.selectionStart, control.selectionEnd).trim();
    const sql = selected || (plan ? query.trim() : "");
    if (!sql) return fail("Select SQL in the editor.");
    if (plan && (!/^(select|with)\b/i.test(sql) || sql.replace(/;$/, "").includes(";")))
      return fail("Choose a single SELECT or WITH query for the query plan.");
    fail("");
    run((plan ? "EXPLAIN QUERY PLAN " : "") + sql);
  }
  return <>
    <div className="data-row">
      <button type="button" disabled={pending} onClick={() => execute(false)}>Run selection</button>
      <button type="button" disabled={pending} onClick={() => execute(true)}>Query plan</button>
      {history.length > 0 && <select aria-label="Recent SQL" value="" onChange={e => {
        if (e.target.value) { fail(""); edit(history[Number(e.target.value)]); }
      }}>
        <option value="">Recent SQL…</option>
        {history.map((sql, i) => <option key={i} value={i}>{sql.replace(/\s+/g, " ").slice(0, 68)}</option>)}
      </select>}
    </div>
    {error && <p role="alert">{error}</p>}
  </>;
}

function SqlConsole({ path, repository }: Source) {
  const [query, edit] = useState(path ? "SELECT name, type FROM sqlite_schema ORDER BY name;" : exampleSql);
  const [submitted, remember] = useState("");
  const [history, keep] = useState<string[]>([]);
  const area = useRef<HTMLTextAreaElement>(null);
  const { data, error, pending, run } = useDataCommand<Results>("database_query");
  function execute(sql: string) {
    if (!sql.trim() || pending) return;
    remember(sql);
    keep(previous => [sql, ...previous.filter(v => v !== sql)].slice(0, 20));
    void run({ repository, path: path || null, query: sql });
  }
  const preview = (name: string) => execute('SELECT * FROM "' + name.replaceAll('"','""') + '";');
  return <div className="data-database" data-source={Boolean(path)}>
    {path && <Schema path={path} repository={repository} preview={preview} busy={!!pending}/>}
    <div className="data-query">
      <div className="data-row"><strong>SQL console</strong>
        <button type="button" className="data-primary" title="Run SQL (⌘Enter or Ctrl+Enter)" disabled={pending || !query.trim()} onClick={() => execute(query)}>
          <Play size={13}/>{pending ? "Running…" : "Run SQL"}
        </button>
      </div>
      <textarea ref={area} aria-label="SQL" value={query} rows={6} spellCheck={false} onChange={e => edit(e.target.value)}
        onKeyDown={event => runShortcut(event, () => execute(query))}/>
      <QueryActions area={area} query={query} run={execute} history={history} edit={edit} pending={!!pending}/>
      <p>{path ? "Read-only snapshot · 64 MiB maximum" : "Scratch starts fresh with each run. Project files stay untouched."} · ⌘Enter / Ctrl+Enter</p>
      {error && <p role="alert">{error}</p>}
      {data && <section aria-label="SQL output">
        <div className="data-row"><strong>Results</strong><small>{data.millis} ms</small></div>
        {submitted !== query && <pre className="data-submitted">{submitted}</pre>}
        {!data.sets.length && !data.truncated && <p role="status">Completed without returning rows.</p>}
        {data.truncated && <p role="status">Stopped at 200 rows or 1 MiB. Narrow the query to continue.</p>}
        {data.sets.map((grid, i) => <ResultTable key={i} grid={grid}/>)}
      </section>}
    </div>
  </div>;
}

function Explorer({ repository, active }: ToolProps) {
  const [path, open] = useState("");
  const [input, type] = useState("");
  const { files, error, partial, refresh } = useDatabases(repository, active);
  const list = useId();
  return <section className="data-tools" aria-label="SQLite explorer">
    <div className="data-row">
      <DatabaseIcon size={16}/><strong>SQLite</strong>
      <button type="button" aria-pressed={!path} onClick={() => open("")}><FlaskConical size={13}/>Scratch</button>
      {repository && <button type="button" aria-label="Refresh databases" onClick={refresh}><RefreshCw size={14}/></button>}
    </div>
    {repository ? <>
      <form className="data-row" onSubmit={e => { e.preventDefault(); if (input.trim()) open(input.trim()); }}>
        <input aria-label="Database path" list={list} value={input} onChange={e => type(e.target.value)}
          autoComplete="off" placeholder="Choose a database or type its relative path"/>
        <datalist id={list}>{files?.slice(0, 500).map(file => <option key={file} value={file}/>)}</datalist>
        <button type="submit" disabled={!input.trim()}>Open</button>
      </form>
      {error && <p role="alert">{error}</p>}
      {!files && !error && <p role="status">Looking for databases…</p>}
      {files && <p>{files.length} SQLite candidates{partial ? " · Partial index" : ""}. Ignored databases can be opened by path.</p>}
    </> : <p>Choose a checkout to open a SQLite file, or use scratch below.</p>}
    {path && <div className="data-row data-current"><LockKeyhole size={13}/><bdi>{path}</bdi></div>}
    <SqlConsole key={path} path={path} repository={repository}/>
  </section>;
}

function Sources(props: ToolProps) {
  const [servers, select] = useState(false);
  const { repository } = props;
  return <div className="data-sources">
    {repository && <div className="data-switch">
      <button type="button" aria-pressed={!servers} onClick={() => select(false)}>SQLite console</button>
      <button type="button" aria-pressed={servers} onClick={() => select(true)}>Database servers</button>
    </div>}
    <div className="data-source" hidden={servers}><Explorer {...props} active={props.active && !servers}/></div>
    {repository && servers && <ServerCatalogue repository={repository} active={props.active}/>}
  </div>;
}

export function Database(props: ToolProps) {
  return <Sources key={props.repository} {...props}/>;
}
