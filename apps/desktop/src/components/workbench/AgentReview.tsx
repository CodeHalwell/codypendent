import { MergeManager } from "./MergeManager.js";
import { useState } from "react";
import { Files } from "lucide-react";
import { PatchReview } from "../PatchReview.js";
import { failure, live, patchSummary, request, type Agent } from "./agentBatch.js";

interface Props { repository: string; agents: Agent[] }

export function AgentReview({ repository, agents }: Props) {
  const [id, setId] = useState<string>();
  const changed = agents.filter(agent => agent.patch);
  const selected = changed.find(agent => agent.id === id) ?? changed[0];
  if (!selected?.patch) return null;
  const summary = patchSummary(changed);
  return <section aria-label="Combined review" className="ag-review">
    <div className="ag-row">
      <Files size={15} /><strong>Review</strong>
      <span>{summary.count} {summary.count === 1 ? "file" : "files"}</span>
      <span className="ag-green">+{summary.additions}</span>
      <span className="ag-red">−{summary.deletions}</span>
    </div>
    {!agents.some(live) && <MergeManager repository={repository} agents={agents} />}
    {summary.overlaps.length > 0 && <div className="ag-notice">Multiple agents changed <bdi>{summary.overlaps.join(", ")}</bdi>. Review their individual patches below.</div>}
    <div className="ag-row">
      {changed.map(agent => <button type="button" className="ag-btn" key={agent.id} aria-pressed={agent === selected}
        onClick={() => setId(agent.id)}>Agent {agents.indexOf(agent) + 1} · +{agent.patch?.additions} −{agent.patch?.deletions}</button>)}
    </div>
    <Diff key={selected.patch.artifact.id} agent={selected} repository={repository} />
  </section>;
}

function Diff({ agent, repository }: { agent: Agent; repository: string }) {
  const [source, setSource] = useState<string>();
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string>();
  const { patch } = agent;
  if (!patch) return null;
  const load = async () => {
    setPending(true);
    setError(undefined);
    try {
      setSource(await request<string>(repository, "agents_patch", { id: agent.id, artifactId: patch.artifact.id }));
    } catch (error) { setError(failure(error)); }
    finally { setPending(false); }
  };
  return <>
    {source === undefined && (patch.preview_truncated || !patch.preview) && <div className="ag-row">
      <span>Partial preview</span>
      <button className="ag-btn" type="button" disabled={pending} onClick={() => void load()}>
        {pending ? "Loading…" : "Load full patch"}
      </button>
    </div>}
    {error && <p className="ag-error" role="alert">{error}</p>}
    <PatchReview source={source ?? patch.preview} label="Agent patch" files={patch.files} runId={agent.run ?? undefined} />
  </>;
}
