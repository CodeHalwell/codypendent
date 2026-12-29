import { useEffect, useId, useState } from "react";
import { GitFork, Play, Plus, RefreshCw, X } from "lucide-react";
import { localConfigClient } from "../localConfig.js";
import { failure, type Task } from "./agentBatch.js";

interface Props {
  active: boolean;
  repair?: string;
  launch: (tasks: Task[]) => Promise<void>;
  back?: () => void;
}

function blank(): Task { return { objective: "", model: "" }; }

function compare(drafts: Task[], tasks: Task[], models?: string[]) {
  const next = models?.find(id => !tasks.some(task => task.model === id && task.objective));
  const target = { objective: drafts[0].objective, model: next ?? "" };
  const empty = drafts.findIndex(task => !task.objective.trim());
  return empty < 0 ? [...drafts, target] : drafts.map((draft, i) => i === empty ? target : draft);
}

function actionLabel(count: number) {
  return count === 1 ? "Run 1 agent" : "Run " + count + " agents";
}

export function AgentTasks({ active, launch, back, repair }: Props) {
  const group = useId();
  const [drafts, setDrafts] = useState(() => repair ? [{ ...blank(), objective: repair }] : [blank(), blank()]);
  const [models, setModels] = useState<string[]>();
  const [error, setError] = useState<string>();
  const [launchError, setLaunchError] = useState<string>();
  const [revision, setRevision] = useState(0);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    if (!active) return;
    let current = true;
    localConfigClient.listModels().then(({ models, pinned }) => {
      if (!current) return;
      const ids = models.map(row => row.id);
      setModels(pinned && ids.includes(pinned) ? [pinned, ...ids.filter(id => id !== pinned)] : ids);
      setError(undefined);
    }).catch(error => { if (current) setError(failure(error)); });
    return () => { current = false; };
  }, [active, revision]);

  const tasks = drafts.map(({ model, objective }) => ({
    model: model || models?.[0] || "", objective: objective.trim(),
  }));
  const valid = !error && tasks.every(task => task.objective && models?.includes(task.model));
  const update = (at: number, changes: Partial<Task>) => setDrafts(current =>
    current.map((draft, index) => index === at ? { ...draft, ...changes } : draft));

  const start = async () => {
    if (!valid || busy) return;
    setBusy(true);
    setLaunchError(undefined);
    try { await launch(tasks); }
    catch (error) { setLaunchError(failure(error)); setBusy(false); }
  };
  return <form onSubmit={event => { event.preventDefault(); void start(); }} className="ag-form">
    <div className="ag-row">
      <GitFork size={15} /><strong>{repair ? "Repair failed test" : "Agent tasks"}</strong>
      {back && <button className="ag-btn ag-end" type="button" disabled={busy} onClick={back}>{repair ? "Cancel repair" : "Back to results"}</button>}
    </div>
    <p>Each Build agent starts from HEAD in a separate worktree. Review their patches here before applying changes.</p>
    <div className="ag-grid">
      {drafts.map((draft, index) => {
        const name = "Agent " + (index + 1);
        return <fieldset className="ag-card" key={index} disabled={busy}>
          <div className="ag-row">
            <label htmlFor={group + "-agent-task-" + index}>{name}</label>
            <select value={draft.model || models?.[0] || ""} aria-label={name + " model"}
              onChange={event => update(index, { model: event.target.value })}>
              {!models?.length && <option value="">{models ? "No models" : "Loading…"}</option>}
              {draft.model && !models?.includes(draft.model) && <option value={draft.model} disabled>Choose a model</option>}
              {models?.map(id => <option key={id} value={id}>{id}</option>)}
            </select>
            {drafts.length > 1 && <button type="button" className="ag-btn ag-icon" aria-label={"Remove " + name}
              onClick={() => setDrafts(drafts.filter((_, i) => index !== i))}><X size={14} /></button>}
          </div>
          <textarea id={group + "-agent-task-" + index} value={draft.objective} rows={3} maxLength={16384}
            onChange={event => update(index, { objective: event.target.value })}
            placeholder={index === 0 ? "Describe the first task…" : "Give this agent a separate task…"} />
        </fieldset>;
      })}
    </div>
    {launchError && <p className="ag-error" role="alert">{launchError}</p>}
    {error && <p className="ag-error" role="alert">{error}</p>}
    {(error || models?.length === 0) && <div className="ag-row">
      {models?.length === 0 && <span>Configure a model in Settings.</span>}
      <button className="ag-btn" type="button" onClick={() => setRevision(r => r + 1)}><RefreshCw size={13} />Reload models</button>
    </div>}
    <div className="ag-row">
      {drafts.length < 4 && <button className="ag-btn" type="button" disabled={busy}
        onClick={() => setDrafts([...drafts, blank()])}><Plus size={14} /> Add agent</button>}
      {drafts.length < 4 && <button className="ag-btn" type="button" disabled={busy || !drafts[0].objective.trim()}
        onClick={() => setDrafts(compare(drafts, tasks, models))}>
        Compare another model
      </button>}
      <button className="ag-btn ag-primary ag-end" type="submit" disabled={!valid || busy}>
        <Play size={13} />{busy ? "Starting…" : actionLabel(drafts.length)}
      </button>
    </div>
  </form>;
}
