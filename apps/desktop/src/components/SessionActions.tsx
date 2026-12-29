import { createContext, useState } from "react";
import type { DaemonState } from "../daemonState.js";
import { attach } from "./ContextShelf.js";
export const ActivityPreference = createContext("Standard");

export function portableContext(s: DaemonState) {
  const items = s.transcript;
  const goals = items.filter((x) => x.type === "user");
  const notes = items.filter((x) => ["assistant", "failure"].includes(x.type));
  const commands = items.filter((x) => x.toolName || x.toolLabel);
  return JSON.stringify(
    {
      original: goals[0]?.text.slice(0, 2000),
      requests: goals.slice(-3).map((x) => x.text.slice(0, 1200)),
      decisionsAndNextSteps: notes.slice(-4).map((x) => x.text.slice(-1500)),
      changes: items
        .filter((x) => x.patchFiles)
        .slice(-4)
        .map((x) => ({ files: x.patchFiles?.slice(0, 50), run: x.patchRunId })),
      attempts: commands.slice(-18).map((x) => [x.toolLabel || x.toolName, x.status ?? "unknown"]),
      failures: commands
        .filter((x) => x.status === "error")
        .slice(-8)
        .map((x) => x.toolLabel || x.toolName),
      pending: items.filter((i) => i.approvalId || i.questionId).map((x) => x.text.slice(0, 300)),
      context: items
        .filter((x) => x.type === "backstage")
        .slice(-2)
        .map((x) => x.text.slice(0, 512)),
    },
    null,
    2,
  );
}
export function SessionActions({
  state,
  ask,
  level,
  change,
}: {
  state: DaemonState;
  ask: (text: string) => void;
  level: string;
  change: (level: string) => void;
}) {
  const [open, show] = useState(false);
  function handoff() {
    attach({
      kind: "Chat",
      source: "Handoff · " + (state.activeSessionTitle || "current chat"),
      text: portableContext(state),
    });
    ask(
      "Continue from the recorded work. Recheck the repository graph, constraints, edits and outstanding tests. Ask again for any required approval. Do not repeat completed side effects.",
    );
    show(false);
  }
  function investigate() {
    const failures = state.transcript.filter((x) => x.type === "failure" || x.status === "error").slice(-6);
    attach({
      kind: "Diagnostics",
      source: "Session diagnostics",
      text: JSON.stringify(
        {
          connection: state.status,
          run: state.runState,
          failures: failures.map((x) => ({
            action: x.toolName,
            reason: x.text.slice(0, 800),
            model: x.modelId,
          })),
        },
        null,
        2,
      ),
    });
    ask(
      "Investigate these diagnostics read-only. Draft a reproducible issue with observed and expected behaviour, evidence, likely cause and a minimal regression test. Redact private data and do not publish.",
    );
    show(false);
  }
  return (
    <>
      <button type="button" aria-expanded={open} onClick={() => show(!open)}>
        Session tools
      </button>
      {open && (
        <>
          <select aria-label="Activity detail" value={level} onChange={(e) => change(e.target.value)}>
            {["Quiet", "Standard", "Detailed"].map((x) => (
              <option key={x}>{x}</option>
            ))}
          </select>
          <button type="button" onClick={handoff}>
            Prepare handoff
          </button>
          <button type="button" onClick={investigate}>
            Investigate an issue
          </button>
          <span>Review the draft, choose a model and send after the current run stops.</span>
        </>
      )}
    </>
  );
}
