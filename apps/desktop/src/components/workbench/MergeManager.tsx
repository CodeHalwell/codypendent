import { useEffect, useRef, useState } from "react";
import { retryFor, type Retry } from "./ReviewRepair.js";
import { ReviewTests, type Command } from "./ReviewTests.js";
import { ReviewSelection, type ReviewFile, type Selection } from "./ReviewSelection.js";
import { GitMerge } from "lucide-react";
import { parsePatchReview } from "../../patchReview.js";
import { PatchReview } from "../PatchReview.js";
import { failure, type Agent } from "./agentBatch.js";
import { canCloseWorkbench } from "./editorGuard.js";
import { filesChanged, project } from "./reviewIO.js";

interface Props { repository: string; agents: Agent[] }
interface Conflict { step: number; path: string; text: string }
interface Choice { step: number; path: string; choice: "ours" | "theirs" | "manual"; text?: string }
interface Review {
  conflicts: Conflict[];
  base: string;
  files: ReviewFile[];
  patch: string;
  version: string;
  report: { passed: boolean; output: string } | null;
  baseline?: { passed: boolean; output: string } | null;
  applied: boolean;
}

type Action = "preview" | "test" | "compare" | "apply";
const progress = { compare: "Testing HEAD and the candidate in separate copies…", preview: "Combining patches…", test: "Running tests in a temporary copy…", apply: "Applying tested changes…" };

function Resolve({ conflict, accept, busy, label }: {
  conflict: Conflict; accept: (choice: Choice) => void; busy: boolean; label: string;
}) {
  const { path, step } = conflict;
  const [text, setText] = useState(conflict.text);
  return <section className="ag-card ag-resolve">
    <strong>Conflict in <bdi>{path}</bdi> · {label}</strong>
    <textarea value={text} rows={9} disabled={busy} aria-label={"Resolve " + path} onChange={e => setText(e.target.value)} />
    <div className="ag-row">
      <button className="ag-btn" type="button" disabled={busy} onClick={() => accept({ path, step, choice: "ours" })}>Keep previous</button>
      <button className="ag-btn" type="button" disabled={busy} onClick={() => accept({ path, step, choice: "theirs" })}>Take incoming</button>
      <button className="ag-btn" type="button" disabled={busy} onClick={() => accept({ path, step, choice: "manual", text })}>Use edited file</button>
    </div>
  </section>;
}

function Candidate({ repository, review, run, busy, retry, objectives }: {
  retry?: Retry; objectives: string[];
  repository: string; review: Review; run: (action: Action, suite?: Command) => void; busy: boolean;
}) {
  const parsed = parsePatchReview(review.patch);
  if (review.applied) return <p className="ag-green" role="status">Applied as unstaged changes. Review them in Changes or choose Review last applied patch to undo.</p>;
  return <>
    <PatchReview source={review.patch} label="Combined patch" files={parsed.files.map(file => file.path)} />
    {parsed.notice ? <p role="alert" className="ag-error">Preview incomplete. Choose fewer changes.</p>
      : <ReviewTests repository={repository} report={review.report} baseline={review.baseline} patch={review.patch}
          version={review.version} retry={retry} objectives={objectives} run={run} busy={busy}/>}
  </>;
}

function Manager({ agents, repository, retry }: Props & { retry?: Retry }) {
  const [selected, setSelected] = useState(() => agents.filter(a => a.patch && a.phase === "completed").map(a => a.id));
  const [selection, restrict] = useState<Selection>();
  const [review, setReview] = useState<Review>();
  const [error, setError] = useState("");
  const [pending, setPending] = useState<Action>();
  const [resolutions, setResolutions] = useState<Choice[]>([]);
  useEffect(() => {
    if (!review?.applied) return;
    const invalidate = (event: Event) => {
      if ((event as CustomEvent).detail?.repository === repository)
        setReview(current => current === review ? undefined : current);
    };
    window.addEventListener("cody-files-changed", invalidate);
    return () => window.removeEventListener("cody-files-changed", invalidate);
  }, [repository, review]);
  const chosen = agents.filter(a => selected.includes(a.id) && a.patch);
  const sources = chosen.map(a => ({ id: a.id, artifact: a.patch!.artifact.id }));
  const toggle = (id: string) => {
    setSelected(ids => ids.includes(id) ? ids.filter(v => v !== id) : [...ids, id]);
    restrict(undefined); setResolutions([]); setReview(undefined); setError("");
  };
  const run = async (action: Action, suite?: Command, choices = resolutions, changes: Selection | null = selection ?? null) => {
    if (action === "apply" && !canCloseWorkbench()) { setError("Finish editing before applying this patch."); return; }
    setPending(action); setError("");
    const request = { action, sources, resolutions: choices, expected: review?.version, confirmed: action === "apply", suite };
    if (action !== "apply" && review) setReview({ ...review, baseline: null, report: null });
    try {
      const next = await project<Review>(repository, "workspace_merge", { request: { ...request, selection: changes } });
      restrict(changes ?? undefined);
      setReview(next); setResolutions(choices);
      if (next.applied) filesChanged(repository);
    } catch (error) { setError(failure(error)); }
    finally { setPending(undefined); }
  };
  const prepared = useRef(false);
  useEffect(() => {
    if (retry && !prepared.current && sources.length) {
      prepared.current = true;
      void run("preview");
    }
  });
  return <div className="ag-card ag-merge">
    <p>Combine agent patches on top of HEAD in a temporary checkout. Local edits stay separate.</p>
    <div className="ag-row">
      {agents.map((agent, i) => agent.patch && <label key={agent.id}>
        <input type="checkbox" checked={selected.includes(agent.id)} onChange={() => toggle(agent.id)} disabled={!!pending} />
        Agent {i + 1}{agent.phase !== "completed" && " · " + agent.phase}
      </label>)}
      <button type="button" className="ag-btn ag-end" disabled={!!pending || sources.length < 1}
        onClick={() => void run("preview", undefined, [], null)}>{sources.length === 1 ? "Preview patch" : "Preview merge"}</button>
    </div>
    {pending && <span role="status">{progress[pending]}</span>}
    {error && <p className="ag-error" role="alert">{error}</p>}
    {review?.conflicts.map(conflict => <Resolve key={conflict.step + ":" + conflict.path} conflict={conflict} busy={!!pending}
      label={"Agent " + (agents.indexOf(chosen[conflict.step]) + 1)}
      accept={choice => void run("preview", undefined, [...resolutions, choice])} />)}
    {review?.patch && !review.applied && <ReviewSelection key={"base:" + review.base} files={review.files} base={review.base}
      busy={!!pending} selection={selection} update={next => void run("preview", undefined, resolutions, next ?? null)}/>}
    {review?.patch && <Candidate repository={repository} retry={retry} objectives={chosen.map(agent => agent.task?.objective).filter(Boolean)} key={review.version} review={review} run={run} busy={!!pending} />}
  </div>;
}

export function MergeManager({ agents, repository }: Props) {
  const retry = retryFor(repository, agents);
  const [open, setOpen] = useState(!!retry);
  const key = agents.map(a => a.patch?.artifact.id).join(":");
  return <>
    <div className="ag-row"><button type="button" className="ag-btn" aria-expanded={open} onClick={() => setOpen(v => !v)}>
      <GitMerge size={14} aria-hidden /> Merge manager
    </button></div>
    <div hidden={!open}><Manager key={key} retry={retry} agents={agents} repository={repository} /></div>
  </>;
}
