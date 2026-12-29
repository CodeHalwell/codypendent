import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Pause, RefreshCw } from "lucide-react";
import { requirePageKey } from "./pageKey.js";

type Engine = "docker" | "kubernetes";
type Request = { engine: "server"; action: string; backend: Backend; port: number; database: string } | {
  engine: Engine;
  action: string;
  context: string;
  namespace?: string;
  target: string;
}
interface Output { stdout: string; stderr: string; command: string[] }
interface Preview { request: Request; command: string[] }
interface Result extends Output { server: boolean; action: string; time: string; subject: string }

const catalog = {
  docker: { contexts: "Contexts", containers: "Containers", stats: "Usage", networks: "Networks", volumes: "Volumes" },
  kubernetes: { contexts: "Contexts", namespaces: "Namespaces", pods: "Pods", deployments: "Deployments",
    services: "Services", events: "Events", usage: "Usage" },
};
const columns: Record<string, string[]> = {
  containers: ["Container", "Image", "Status", "Ports"],
  stats: ["Container", "CPU", "Memory", "Network I/O"],
  pods: ["Pod", "Phase", "Node", "Images"],
  networks: ["Network", "Driver", "Scope"],
  volumes: ["Volume", "Driver"],
  contexts: ["Context"],
  namespaces: ["Namespace"],
};

function useInspection(repository: string, active: boolean) {
  const [result, show] = useState<Result>();
  const [preview, review] = useState<Preview>();
  const [watch, repeat] = useState<Preview>();
  const [busy, setBusy] = useState(false);
  const [error, fail] = useState("");
  const sequence = useRef(0);
  function stop() {
    sequence.current++;
    repeat(undefined);
    review(undefined);
    setBusy(false);
  }
  function display(request: Request, output: Output, confirmed?: string[], live = false) {
    if (!confirmed) return review({ request, command: output.command });
    const subject = "target" in request && ["logs", "details"].includes(request.action) ? request.target : request.action;
    show({ ...output, action: request.action, server: request.engine === "server", subject, time: new Date().toLocaleTimeString() });
    if (live) repeat({ request, command: confirmed });
  }
  async function inspect(request: Request, confirmed?: string[], live = false) {
    if (busy || !active || document.hidden) return;
    const id = ++sequence.current;
    setBusy(true);
    fail("");
    review(undefined);
    repeat(undefined);
    try {
      const args = { pageKey: requirePageKey(), repository, request, confirmed: confirmed ?? null };
      const output = await invoke<Output>("inspect_resources", args);
      if (id === sequence.current) display(request, output, confirmed, live);
    } catch (error) {
      if (id === sequence.current) fail(String(error));
    } finally {
      if (id === sequence.current) setBusy(false);
    }
  }
  useEffect(() => {
    if (!active) stop();
    const hide = () => { if (document.hidden) stop(); };
    document.addEventListener("visibilitychange", hide);
    return () => { sequence.current++; document.removeEventListener("visibilitychange", hide); };
  }, [active]);
  useEffect(() => {
    if (!watch || !active) return;
    const timer = window.setTimeout(() => void inspect(watch.request, watch.command, true), 15000);
    return () => window.clearTimeout(timer);
  }, [active, watch]);
  function reset() {
    stop();
    show(undefined);
    fail("");
  }
  return { preview, result, watch, busy, error, inspect, stop, reset };
}

function argv(args: string[]) {
  return args.map(v => /^[a-zA-Z0-9_./:@=-]+$/.test(v) ? v : JSON.stringify(v)).join(" ");
}

function Rows({ result, pick, disabled }: {
  result: Result; pick?: (target: string) => void; disabled: boolean;
}) {
  const [filter, search] = useState("");
  const headers = result.server ? undefined : columns[result.action];
  const lines = result.stdout.split("\n").filter(line => line.trim());
  const visible = lines.filter(line => line.toLowerCase().includes(filter.toLowerCase()));
  return <div className="resource-rows">
    {result.stderr && <pre>{result.stderr}</pre>}
    {!lines.length && !result.stderr && <p>No results.</p>}
    {!!lines.length && <>
      <div className="dev-row">
        <input type="search" aria-label="Filter output" placeholder="Filter output" value={filter}
          onChange={e => search(e.target.value)}/>
        <small>{visible.length} / {lines.length}</small>
      </div>
      {headers ? <div className="resource-grid" tabIndex={0}>
        <table aria-label="Resources">
          <thead><tr>{headers.map(name => <th key={name}>{name}</th>)}</tr></thead>
          <tbody>{visible.slice(0, 500).map((line, i) => {
            const parts = line.split("\t");
            return <tr key={i}>{headers.map((name, index) => <td key={name}>
              {!index && pick ? <button type="button" disabled={disabled} onClick={() => pick(parts[0])}>{parts[0]}</button>
                : parts[index] || "—"}
            </td>)}</tr>;
          })}</tbody>
        </table>
        {visible.length > 500 && <p>Showing the first 500 matches. Narrow the filter for more.</p>}
      </div> : <pre tabIndex={0}>{visible.join("\n")}</pre>}
    </>}
  </div>;
}

function Review({ job }: { job: ReturnType<typeof useInspection> }) {
  const { preview, stop, inspect } = job;
  if (!preview) return null;
  const { request, command } = preview;
  return <section className="dev-approve" aria-label="Review inspection">
    <strong>Review read-only command</strong>
    <pre className="project-argv">{argv(command)}</pre>
    <p>Use a trusted CLI context. Its configuration may run local authentication helpers. Logs can contain sensitive data.</p>
    <div className="dev-row">
      <button type="button" onClick={stop}>Cancel</button>
      <button type="button" className="dev-primary" onClick={() => void inspect(request, command)}>Run once</button>
      <button type="button" onClick={() => void inspect(request, command, true)}>Refresh every 15s</button>
    </div>
  </section>;
}

export function Resources({ engine, repository, active }: { engine: Engine; repository: string; active: boolean }) {
  const kubernetes = engine === "kubernetes";
  const [context, setContext] = useState("");
  const [namespace, setNamespace] = useState("default");
  const [target, choose] = useState("");
  const job = useInspection(repository, active);
  const { busy, result, preview } = job;
  const disabled = busy || !!preview;
  function changeContext(value: string) { job.reset(); setContext(value); choose(""); }
  function changeNamespace(value: string) { job.reset(); setNamespace(value); choose(""); }
  function selectTarget(value: string) { job.stop(); choose(value); }
  const selections: Record<string, (value: string) => void> = {
    contexts: changeContext, namespaces: changeNamespace, pods: selectTarget, containers: selectTarget, stats: selectTarget,
  };
  function run(action: string) {
    void job.inspect({ engine, action, target, context, ...(kubernetes && { namespace }) });
  }
  const ready = !!context && (!kubernetes || !!namespace);
  return <section className="resource-panel" aria-label="Resource inspection">
    <p>Choose a context via Contexts or type its name. Uses the default {kubernetes ? "~/.kube/config" : "Docker configuration"}.</p>
    <div className="dev-row">
      <input aria-label="CLI context" placeholder="Context name" value={context} disabled={disabled}
        onChange={e => changeContext(e.target.value.trim())}/>
      {kubernetes && <input aria-label="Namespace" placeholder="Namespace" value={namespace} disabled={disabled}
        onChange={e => changeNamespace(e.target.value.trim())}/>}
    </div>
    <div className="dev-row">
      {Object.entries(catalog[engine]).map(([action, label]) => <button type="button" key={action}
        aria-pressed={result?.action === action} onClick={() => run(action)}
        disabled={disabled || (action !== "contexts" && !(action === "namespaces" ? context : ready))}>{label}</button>)}
    </div>
    <div className="dev-row">
      <input aria-label="Resource name" placeholder={kubernetes ? "Pod name" : "Container name"} disabled={disabled}
        value={target} onChange={e => selectTarget(e.target.value.trim())}/>
      <button type="button" disabled={disabled || !ready || !target} onClick={() => run("details")}>Inspect</button>
      <button type="button" disabled={disabled || !ready || !target} onClick={() => run("logs")}>Logs</button>
    </div>
    <OutputPanel job={job} selections={selections}/>
  </section>;
}

function OutputPanel({ job, selections }: {
  job: ReturnType<typeof useInspection>; selections?: Record<string, (subject: string) => void>;
}) {
  const { busy, result, preview, watch } = job;
  return <>
    <Review job={job}/>
    {busy && <p role="status"><RefreshCw size={12}/> Reading…</p>}
    {job.error && <p role="alert">{job.error}</p>}
    {result && <>
      <div className="dev-row">
        <bdi>{job.error ? "Previous result" : "Last read"} · {result.subject} · {result.time}</bdi>
        {watch && <button type="button" onClick={job.stop}><Pause size={13}/>Pause 15s refresh</button>}
        <button type="button" onClick={job.reset}>Clear output</button>
      </div>
      <details><summary>Command</summary><pre className="project-argv">{argv(result.command)}</pre></details>
      <Rows key={argv(result.command)} result={result} pick={selections?.[result.action]} disabled={busy || !!preview}/>
    </>}
  </>;
}

const databases = {
  postgres: { name: "PostgreSQL", command: "psql", port: "5432", database: "postgres" },
  mySql: { name: "MySQL", command: "mysql", port: "3306", database: "information_schema" },
  sqlServer: { name: "SQL Server", command: "sqlcmd", port: "1433", database: "master" },
  redis: { name: "Redis", command: "redis-cli", port: "6379", database: "" },
};
type Backend = keyof typeof databases;
const redisReports = { keyspace: "Keyspace", memory: "Memory", stats: "Statistics" };
const schemaReports = { databases: "Databases", tables: "Tables", columns: "Columns", indexes: "Indexes" };

function ServerView({ backend, repository, active }: { backend: Backend; repository: string; active: boolean }) {
  const defaults = databases[backend];
  const job = useInspection(repository, active);
  const disabled = job.busy || !!job.preview;
  const [port, setPort] = useState(defaults.port);
  const [database, setDatabase] = useState(defaults.database);
  const redis = backend === "redis";
  const valid = /^\d{1,5}$/.test(port) && Number(port) > 0 && Number(port) <= 65535 && (redis || !!database);
  const reports = redis ? redisReports : schemaReports;
  return <section aria-label="Server catalogue" className="resource-panel">
    <p>Read-only reports via {defaults.command} on 127.0.0.1. Uses the installed CLI’s local authentication settings.
      No password prompts. Server data stays in this panel.</p>
    <div className="data-row">
      <label>Port <input aria-label="Server port" disabled={disabled} value={port} inputMode="numeric"
        onChange={e => { job.reset(); setPort(e.target.value.trim()); }}/></label>
      {!redis && <label>Database <input aria-label="Server database" disabled={disabled} value={database}
        onChange={e => { job.reset(); setDatabase(e.target.value.trim()); }}/></label>}
    </div>
    <div className="data-row">
      {Object.entries(reports).map(([action, name]) => <button key={action} type="button"
        disabled={disabled || !valid} aria-pressed={job.result?.action === action}
        onClick={() => void job.inspect({ engine: "server", backend, action, port: Number(port), database })}>
        {name}
      </button>)}
    </div>
    <OutputPanel job={job}/>
  </section>;
}

export function ServerCatalogue({ repository, active }: { repository: string; active: boolean }) {
  const [backend, select] = useState<Backend>("postgres");
  return <div className="data-tools" aria-label="Database servers">
    <div className="data-row">
      <strong>Local servers</strong>
      <select aria-label="Database engine" value={backend} onChange={e => select(e.target.value as Backend)}>
        {Object.entries(databases).map(([key, db]) => <option key={key} value={key}>{db.name}</option>)}
      </select>
    </div>
    <ServerView key={backend} backend={backend} repository={repository} active={active}/>
  </div>;
}
