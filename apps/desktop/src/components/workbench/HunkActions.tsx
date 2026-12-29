import { useState } from "react";
import type { ReviewHunk } from "../../patchReview.js";
import { canCloseWorkbench } from "./editorGuard.js";
import { filesChanged, project } from "./reviewIO.js";
import { Message } from "./workspace.js";

interface Props {
  repository: string;
  change: { path: string; staged: boolean; status: string };
  expected: string;
  hunk: ReviewHunk;
  index: number;
  refresh: () => void;
  onAsk?: (text: string) => void;
}

function requestRevision(hunk: ReviewHunk, path: string) {
  const rows = hunk.lines.map(line => {
    const prefix = { addition: "+", deletion: "-", context: " ", note: "" }[line.kind];
    return prefix + line.text;
  });
  const patch = [hunk.header, ...rows].join("\n");
  return "Please revise this change in " + path + ". Preserve other changes in the file.\n\n"
    + patch.slice(0, 12000) + (patch.length > 12000 ? "\n[Excerpt ends]" : "") + "\n\nRequested revision: ";
}

export function HunkActions({ repository, change, expected, hunk, index, refresh, onAsk }: Props) {
  const [confirm, setConfirm] = useState<string>();
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const { path, staged, status } = change;
  const number = index + 1;
  const supported = status === "M";
  const submit = async (action: "stage" | "unstage" | "revert") => {
    if (action === "revert" && !canCloseWorkbench()) { setError("Finish editing before discarding a hunk."); return; }
    setBusy(true); setError("");
    const request = { action, path, status, expected, confirmed: action === "revert" && confirm === expected };
    try {
      await project(repository, "workspace_hunk", { hunk: index, request });
      if (action === "revert") filesChanged(repository);
      refresh();
    } catch (error) { setError(String(error)); }
    finally { setBusy(false); setConfirm(undefined); }
  };
  return <div className="wb-hunk-tools">
    {confirm === expected ? <div className="wb-actions-row">
      <span>Discard hunk {number} in <bdi>{path}</bdi>? This cannot be undone.</span>
      <button type="button" disabled={busy} onClick={() => setConfirm(undefined)}>Cancel</button>
      <button type="button" className="wb-discard" disabled={busy} onClick={() => void submit("revert")}>Confirm discard</button>
    </div> : <div className="wb-actions-row">
      {onAsk && <button type="button" onClick={() => onAsk(requestRevision(hunk, path))}>Revise hunk {number}</button>}
      {supported && !staged && <button type="button" disabled={busy} onClick={() => setConfirm(expected)}>Discard hunk {number}…</button>}
      {supported && <button type="button" disabled={busy} onClick={() => void submit(staged ? "unstage" : "stage")}>
        {staged ? "Unstage" : "Stage"} hunk {number}
      </button>}
    </div>}
    {error && <Message error>{error}</Message>}
  </div>;
}
