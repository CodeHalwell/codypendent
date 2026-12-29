import { CommitGraph } from "./CommitGraph.js";
import { useEffect, useState } from "react";
import { canCloseWorkbench } from "./editorGuard.js";
import { filesChanged, project } from "./reviewIO.js";
import { Message, Refresh } from "./workspace.js";

interface Branches { current: string; names: string[]; graph: string; version: string }
interface Edit { action: "create" | "switch" | "delete"; name: string; expected: string }

export function BranchPanel({ repository, revision, active }: {
  repository: string; revision: number; active: boolean;
}) {
  const [refresh, setRefresh] = useState(0);
  const [branches, setBranches] = useState<Branches>();
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [selected, select] = useState("");
  useEffect(() => {
    if (!active) return;
    let current = true;
    setBranches(undefined); setError("");
    void project<Branches>(repository, "workspace_branches", {}).then(data => {
      if (current) { setBranches(data); select(data.current); }
    }, error => { if (current) setError(String(error)); });
    return () => { current = false; };
  }, [active, repository, revision, refresh]);

  const edit = async (change: Edit) => {
    if (!canCloseWorkbench()) { setError("Finish editing before changing branches."); return; }
    setBusy(true); setError("");
    try {
      const next = await project<Branches>(repository, "workspace_branches", { edit: change });
      setBranches(next); select(change.action === "create" ? change.name : next.current);
      if (change.action === "switch") filesChanged(repository);
    } catch (error) { setError(String(error)); }
    finally { setBusy(false); }
  };
  return <section className="branch-panel" aria-label="Local branches and history">
    <div className="branch-picker">
      <strong className="wb-title">{branches ? branches.current || "Detached HEAD" : "Local branches"}</strong>
      <Refresh label="Refresh branches" onClick={() => setRefresh(n => n + 1)} />
    </div>
    {error && <Message error>{error}</Message>}
    {branches ? <BranchControls key={branches.version} branches={branches} selected={selected}
      select={select} busy={busy} edit={edit} /> : !error && <Message>Reading branch history…</Message>}
  </section>;
}

function BranchControls({ branches, busy, selected, select, edit }: {
  branches: Branches; busy: boolean; selected: string; select: (name: string) => void; edit: (change: Edit) => void;
}) {
  const [name, setName] = useState("");
  const [deleting, setDeleting] = useState(false);
  const disabled = busy || !selected || selected === branches.current;
  function submit(action: Edit["action"], value = selected) {
    setDeleting(false);
    edit({ action, name: value, expected: branches.version });
  }
  return <>
    <div className="branch-picker">
      <select aria-label="Local branch" value={selected} disabled={busy}
        onChange={e => { select(e.target.value); setDeleting(false); }}>
        {!branches.names.includes(branches.current) && <option value={branches.current} disabled>Choose branch</option>}
        {branches.names.map(branch => <option key={branch}>{branch}</option>)}
      </select>
      <button type="button" disabled={disabled} onClick={() => submit("switch")}>Switch</button>
      <button type="button" disabled={disabled} onClick={() => setDeleting(true)}>Delete…</button>
    </div>
    {deleting && <div className="wb-actions-row">
      <span>Delete merged local branch <bdi>{selected}</bdi>?</span>
      <button type="button" onClick={() => setDeleting(false)}>Cancel</button>
      <button type="button" disabled={disabled} className="wb-discard" onClick={() => submit("delete")}>Confirm delete</button>
    </div>}
    <form className="branch-picker" onSubmit={e => { e.preventDefault(); if (name.trim() && !busy) submit("create", name.trim()); }}>
      <input value={name} aria-label="New branch name" placeholder="New branch from HEAD"
        onChange={e => setName(e.target.value)} disabled={busy} />
      <button type="submit" disabled={busy || !name.trim()}>Create</button>
    </form>
    {branches.graph ? <CommitGraph graph={branches.graph} /> : <Message>No commits yet.</Message>}
  </>;
}
