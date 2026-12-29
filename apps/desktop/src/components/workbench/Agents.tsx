import { useState } from "react";
import { ArrowUpRight, GitFork, Plus, Square } from "lucide-react";
import { canReviewApproval } from "../../approval.js";
import { ActionReview, approvalRiskText } from "../ActionReview.js";
import { QuestionCard } from "../QuestionCard.js";
import { AgentTasks } from "./AgentTasks.js";
import { AgentReview } from "./AgentReview.js";
import { failure, live, request, useBatch, type Agent } from "./agentBatch.js";
import { AgentCheckpoint } from "./AgentCheckpoint.js";
import { trackRepair } from "./ReviewRepair.js";
import { repairPrompt, requestRepair, useRepair, type RepairTarget } from "./testEvidence.js";
import type { Task } from "./agentBatch.js";
import "./agents.css";

interface Props {
  repository: string | null;
  active: boolean;
  onOpenSession?: (sessionId: string) => void;
}

export function Agents({ repository, ...props }: Props) {
  return <div className="wb-agents">
    {repository ? <Batch key={repository} repository={repository} {...props} />
      : <p>Choose a Git repository to run parallel agents.</p>}
  </div>;
}

type BatchProps = Props & { repository: string };

function Repair({ repository, active, target, previous, launch }: BatchProps & {
  target: RepairTarget; previous: boolean; launch: (tasks: Task[]) => Promise<Agent[]>;
}) {
  const dismiss = () => requestRepair(repository);
  return <>
    <p>Review the task and model before starting. {previous && "This will replace the displayed batch. Previous sessions remain in chat."}</p>
    <AgentTasks active={active} repair={repairPrompt(target)} back={dismiss}
      launch={async tasks => {
        const next = await launch(tasks);
        if (target.kind === "verification") trackRepair(repository, next, target);
        dismiss();
      }} />
  </>;
}

function Batch({ repository, active, onOpenSession }: BatchProps) {
  const { batch, error, refresh, launch } = useBatch(repository, active);
  const repair = useRepair(repository);
  const available = batch && !batch.some(live);
  const [editing, setEditing] = useState(false);
  return <>
    {available && <AgentCheckpoint repository={repository}/>}
    {repair && available && <Repair key={JSON.stringify(repair)} active={active} target={repair}
      repository={repository} previous={!!batch.length} launch={async tasks => { const next = await launch(tasks); setEditing(false); return next; }}/>}
    {repair && batch && !available && <p className="ag-notice">Finish the running batch before starting the repair.</p>}
    <div hidden={!!repair && !!available}>
      <BatchView {...{ repository, onOpenSession, batch, error, refresh, launch, editing, setEditing }} active={active && !repair} />
    </div>
  </>;
}

function BatchView({ repository, active, onOpenSession, batch, error, refresh, launch, editing, setEditing }: BatchProps & ReturnType<typeof useBatch> & {
  editing: boolean; setEditing: (editing: boolean) => void;
}) {
  const [stopError, setStopError] = useState<string>();
  if (error) return <div className="ag-row">
    <p role="alert" className="ag-error">{error}</p>
    <button type="button" className="ag-btn" onClick={refresh}>Retry</button>
  </div>;
  if (!batch) return <p role="status">Loading agents…</p>;
  const running = batch.filter(live);
  if (!batch.length || editing && !running.length) {
    return <AgentTasks active={active} back={batch.length ? () => setEditing(false) : undefined}
      launch={async tasks => { await launch(tasks); setEditing(false); }} />;
  }

  const stop = async (agents: Agent[]) => {
    setStopError(undefined);
    try { await Promise.all(agents.map(({ id }) => request(repository, "agents_cancel", { id }))); }
    catch (error) { setStopError(failure(error)); }
    refresh();
  };
  const stoppable = running.filter(agent => agent.phase !== "stopping");
  return <>
    <div className="ag-row">
      <GitFork size={15} />
      <strong role="status">{batch.length - running.length} of {batch.length} finished</strong>
      {running.length ? <button type="button" className="ag-btn ag-end" disabled={!stoppable.length}
        onClick={() => void stop(stoppable)}><Square size={12} /> Stop all</button>
        : <button type="button" className="ag-btn ag-end" onClick={() => setEditing(true)}><Plus size={14} /> New batch</button>}
    </div>
    {stopError && <p className="ag-error" role="alert">{stopError}</p>}
    <div className="ag-grid">
      {batch.map((agent, index) => <AgentCard key={agent.id} agent={agent} index={index} repository={repository}
        onStop={() => void stop([agent])} onOpenSession={onOpenSession} />)}
    </div>
    <AgentReview repository={repository} agents={batch} />
    {!running.length && !batch.some(agent => agent.patch) && <p>No proposed patches.</p>}
  </>;
}

interface CardProps {
  agent: Agent;
  index: number;
  repository: string;
  onStop: () => void;
  onOpenSession?: Props["onOpenSession"];
}

function AgentCard({ agent, index, repository, onStop, onOpenSession }: CardProps) {
  const { id, phase, task, session, approvals, questions } = agent;
  const name = "Agent " + (index + 1);
  const waiting = (approvals.length || questions.length) && phase !== "stopping";
  return <section className="ag-card" aria-label={name}>
    <div className="ag-row">
      <strong>{name}</strong>
      <span className="ag-phase" data-phase={waiting ? "waiting" : phase}>{waiting ? "Needs input" : phase}</span>
      {live(agent) && <button className="ag-btn ag-icon ag-end" type="button" aria-label={"Stop " + name}
        title={"Stop " + name} disabled={phase === "stopping"} onClick={onStop}><Square size={12} /></button>}
    </div>
    <div className="ag-objective">{task.objective}</div>
    <div className="ag-row">
      <span className="ag-model">{task.model}</span>
      <span>{agent.tools} {agent.tools === 1 ? "tool call" : "tool calls"}</span>
      {session && onOpenSession && <button type="button" className="ag-btn ag-end"
        onClick={() => onOpenSession(session)}>Session <ArrowUpRight size={13} /></button>}
    </div>
    {agent.activity && !waiting && <p>{agent.activity}</p>}
    {agent.error && <p role="alert" className="ag-error">{failure(agent.error)}</p>}
    {waiting ? <>
      {approvals.map(approval => <Approval key={approval.approval_id + ":" + approval.revision} approval={approval} repository={repository} id={id} />)}
      {questions.map(({ question_id, questions, revision }) => <QuestionCard revision={revision} key={question_id} questionId={question_id}
        prompts={questions} onResolve={(questionId, outcome) => request<void>(repository, "agents_answer", { id, questionId, outcome, revision })} />)}
    </> : null}
    {agent.reply && <div className="ag-reply" tabIndex={0}>{agent.reply}</div>}
  </section>;
}

function Approval({ approval, repository, id }: { approval: Agent["approvals"][number]; repository: string; id: string }) {
  const [sending, setSending] = useState(false);
  const [error, setError] = useState<string>();
  const { approval_id, action, risk } = approval;
  const decide = async (approve: boolean) => {
    setSending(true);
    setError(undefined);
    try { await request(repository, "agents_approve", { id, approvalId: approval_id, approve, revision: approval.revision }); }
    catch (error) { setError(failure(error)); setSending(false); }
  };
  return <section aria-label="Approval request" className="ag-notice">
    <strong>{risk.level.type} risk</strong>
    <ActionReview action={action} fallback="Review agent action" />
    {risk.reasons?.map(approvalRiskText).filter(Boolean).join(" ")}
    {risk.reasons?.some(reason => !approvalRiskText(reason)) && <details>
      <summary>Policy details</summary><pre>{JSON.stringify(risk, null, 2)}</pre>
    </details>}
    {!canReviewApproval(action) && <p>This version cannot review the requested action.</p>}
    {error && <p role="alert" className="ag-error">{error}</p>}
    <div className="ag-row">
      <button type="button" className="ag-btn" disabled={sending} onClick={() => void decide(false)}>Reject</button>
      <button type="button" className="ag-btn" disabled={sending || !canReviewApproval(action)}
        onClick={() => void decide(true)}>Approve once</button>
    </div>
  </section>;
}
