import { useEffect, useState } from "react";
import { CheckpointHistory, completePatch } from "./CheckpointHistory.js";
import { History, Undo2 } from "lucide-react";
import { PatchReview } from "../PatchReview.js";
import { failure } from "./agentBatch.js";
import { canCloseWorkbench } from "./editorGuard.js";
import { filesChanged, project } from "./reviewIO.js";

interface Receipt { patch: string; version: string; applied: boolean }

export function AgentCheckpoint({ repository }: { repository: string }) {
  const [history, toggle] = useState(false);
  const [receipt, show] = useState<Receipt>();
  const [error, warn] = useState("");
  const [busy, wait] = useState(false);
  useEffect(() => {
    const clear = () => show(undefined);
    window.addEventListener("cody-files-changed", clear);
    return () => window.removeEventListener("cody-files-changed", clear);
  }, []);
  async function inspect(confirm = false) {
    if (busy) return;
    if (confirm && !canCloseWorkbench()) return warn("Finish editing before undoing this patch.");
    toggle(false);
    wait(true);
    warn("");
    const request = { action: confirm ? "undo" : "checkpoint", sources: [], expected: receipt?.version, confirmed: confirm };
    try {
      const result = await project<Receipt>(repository, "workspace_merge", { request });
      if (result.applied) filesChanged(repository);
      if (!result.applied && result.patch && !completePatch(result.patch)) throw Error("Use checkpoint history to review fewer files.");
      show(result);
    } catch (e) { warn(failure(e)); show(undefined); }
    finally { wait(false); }
  }
  return <div className="ag-checkpoint">
    <div className="ag-row">
      <button type="button" className="ag-btn" disabled={busy} onClick={() => void inspect()}>
        <Undo2 size={13}/> Review last applied patch
      </button>
      <button type="button" className="ag-btn" disabled={busy} aria-expanded={history}
        onClick={() => { show(undefined); warn(""); toggle(!history); }}>
        <History size={13}/> Checkpoint history
      </button>
      {receipt && <button type="button" className="ag-btn" disabled={busy} onClick={() => show(undefined)}>Dismiss</button>}
      {busy && <span role="status">Checking working files…</span>}
    </div>
    {history && <CheckpointHistory repository={repository} close={() => toggle(false)}/>}
    {error && <p className="ag-error" role="alert">{error}</p>}
    {receipt?.applied && <p className="ag-green" role="status">Agent patch undone. Other files were left alone.</p>}
    {receipt && !receipt.patch && <p>No applied patch is recorded for this checkout.</p>}
    {receipt?.patch && !receipt.applied && <section className="ag-card">
      <PatchReview source={receipt.patch} label="Changes to undo"/>
      <p>Undo only the changes shown above. This stops if a touched file has been edited, staged or committed.</p>
      <div className="ag-row">
        <button type="button" className="ag-btn" disabled={busy} onClick={() => show(undefined)}>Cancel</button>
        <button type="button" className="ag-btn ag-primary" disabled={busy} onClick={() => void inspect(true)}>Confirm undo</button>
      </div>
    </section>}
  </div>;
}
