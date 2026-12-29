import { useEffect, useState } from "react";
import { MAX_DISPLAY_LINE, parsePatchReview } from "../../patchReview.js";
import { PatchReview } from "../PatchReview.js";
import { failure } from "./agentBatch.js";
import { canCloseWorkbench } from "./editorGuard.js";
import { countLabel } from "./useDiscovery.js";
import { filesChanged, project } from "./reviewIO.js";

const stateLabel = {
  ready: "Unchanged", undone: "Undone", inactive: "Inactive", head_changed: "HEAD changed",
  staged: "Staged", edited: "Edited since apply", unavailable: "Unavailable",
};
const statusLabel = { applied: "Applied", undone: "Undone", interrupted: "Interrupted", archived: "Archived" };

interface Entry {
  id: string; at: number; head: string; version: string; status: keyof typeof statusLabel;
  files: Record<string, keyof typeof stateLabel>; selective: boolean;
}
interface Result { history: Entry[]; patch: string; version: string; applied: boolean }
interface Props { repository: string; close: () => void }

export function completePatch(patch: string) {
  const parsed = parsePatchReview(patch);
  if (parsed.notice || !parsed.files.length) return false;
  return !parsed.files.some(file => file.hunks.some(hunk => hunk.lines.some(line =>
    (line.kind === "addition" || line.kind === "deletion") && line.text.length > MAX_DISPLAY_LINE)));
}

function date(entry: Entry) {
  return entry.at ? new Date(entry.at * 1000).toLocaleString() : "Earlier version";
}

function Choices({ entry, paths, change, busy }: {
  entry: Entry; paths: string[]; change: (paths: string[]) => void; busy: boolean;
}) {
  const entries = Object.entries(entry.files);
  const ready = entries.filter(([, state]) => state === "ready").map(([path]) => path);
  return <>
    <div className="ag-row">
      <span>Base <code>{entry.head.slice(0, 9)}</code> · Tested patch <code>{entry.version.slice(0, 10)}</code></span>
      {entry.selective && ready.length > 0 && <button type="button" className="ag-btn ag-end" disabled={busy}
        onClick={() => change(paths.length === ready.length ? [] : ready)}>{paths.length === ready.length ? "Clear selection" : "Select unchanged"}</button>}
    </div>
    <div className="ag-checkpoint-files">
      {entries.map(([path, state]) => <label key={path}>
        <input type="checkbox" aria-label={"Undo " + path} checked={paths.includes(path)}
          disabled={busy || state !== "ready" || !entry.selective} onChange={e =>
            change(e.target.checked ? [...paths, path] : paths.filter(p => p !== path))}/>
        <bdi>{path}</bdi><small data-state={state}>{stateLabel[state]}</small>
      </label>)}
    </div>
    {!entry.selective && <p>Older checkpoints can only be undone as a group.</p>}
    {entry.status === "interrupted" && <p>Apply was interrupted. Check the working tree manually.</p>}
    {entry.status === "archived" && <p>A later apply started from a clean checkout. This record is read-only.</p>}
  </>;
}

function Rollback({ entry, repository, finish }: { entry: Entry; repository: string; finish: (count: number) => void }) {
  const [paths, choose] = useState(() => Object.keys(entry.files).filter(path => entry.files[path] === "ready"));
  const [preview, show] = useState<Result>();
  const [busy, wait] = useState(false);
  const [error, warn] = useState("");
  const change = (paths: string[]) => { choose(paths); show(undefined); warn(""); };
  const allowed = paths.length > 0 && (entry.selective || paths.length === Object.keys(entry.files).length);
  async function run() {
    if (busy || !allowed) return;
    if (preview && !canCloseWorkbench()) return warn("Finish editing before undoing changes.");
    const request = preview
      ? { action: "rollback", id: entry.id, paths, sources: [], expected: preview.version, confirmed: true }
      : { action: "inspect", id: entry.id, paths, sources: [] };
    wait(true); warn("");
    try {
      const result = await project<Result>(repository, "workspace_merge", { request });
      if (result.applied) finish(paths.length);
      else if (completePatch(result.patch)) show(result);
      else warn("The complete change cannot be displayed. Select fewer files.");
    } catch (error) { warn(failure(error)); show(undefined); }
    finally { wait(false); }
  }
  return <>
    <Choices entry={entry} paths={paths} change={change} busy={busy}/>
    {error && <p role="alert" className="ag-error">{error}</p>}
    {preview && <>
      <PatchReview source={preview.patch} label="Selected agent changes to undo"/>
      <p>Undo the changes shown above. Every selected file will be checked again.</p>
    </>}
    {entry.status === "applied" && <div className="ag-row">
      <button className="ag-btn ag-primary" type="button" disabled={busy || !allowed} onClick={() => void run()}>
        {preview ? "Confirm selected undo" : "Preview selected undo"}
      </button>
      {preview && <button className="ag-btn" type="button" disabled={busy} onClick={() => show(undefined)}>Cancel undo</button>}
      {busy && <span role="status">Checking selected files…</span>}
    </div>}
  </>;
}

export function CheckpointHistory({ repository, close }: Props) {
  const [refresh, update] = useState(0);
  const [history, setHistory] = useState<Entry[]>();
  const [error, warn] = useState("");
  const [id, select] = useState("");
  const [count, setCount] = useState(0);
  useEffect(() => {
    const changed = (event: Event) => {
      if ((event as CustomEvent).detail?.repository === repository) update(n => n + 1);
    };
    window.addEventListener("cody-files-changed", changed);
    return () => window.removeEventListener("cody-files-changed", changed);
  }, [repository]);
  useEffect(() => {
    let current = true;
    warn(""); setHistory(undefined);
    const request = { action: "history", sources: [] };
    void project<Result>(repository, "workspace_merge", { request }).then(result => {
      if (current) setHistory(result.history);
    }, error => { if (current) warn(failure(error)); });
    return () => { current = false; };
  }, [repository, refresh]);
  const entry = history?.find(item => item.id === id) ?? history?.[0];
  const finish = (n: number) => { setCount(n); filesChanged(repository); };
  return <section className="ag-card" aria-label="Agent checkpoint history">
    <div className="ag-row">
      <strong>Checkpoint history</strong>
      <button type="button" className="ag-btn ag-end" onClick={() => { setCount(0); update(n => n + 1); }}>Refresh history</button>
      <button type="button" className="ag-btn" onClick={close}>Close history</button>
    </div>
    <p>Up to 24 recent applies on this checkout. History stores file paths and hashes locally.</p>
    {count > 0 && <p role="status" className="ag-green">Undid agent changes in {count} {count === 1 ? "file" : "files"}.</p>}
    {error && <p role="alert" className="ag-error">{error}</p>}
    {!error && !history && <p role="status">Reading checkpoint history…</p>}
    {history?.length === 0 && <p>No checkpoints on this checkout.</p>}
    {history && entry && <>
      <select aria-label="Applied checkpoints" value={entry.id} onChange={e => { setCount(0); select(e.target.value); }}>
        {history.map(row => <option key={row.id} value={row.id}>
          {date(row)} · {statusLabel[row.status]} · {countLabel(Object.keys(row.files).length, "file")} · {row.version.slice(0, 8)}
        </option>)}
      </select>
      <Rollback key={entry.id} repository={repository} entry={entry} finish={finish} />
    </>}
  </section>;
}
