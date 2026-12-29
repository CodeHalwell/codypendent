import { createContext, useContext, useState } from "react";
import type { TranscriptItem } from "../../types.js";
import { PatchReview, type OpenReviewFile } from "../PatchReview.js";
import { project } from "./reviewIO.js";

export const ReviewTurns = createContext<{ items: TranscriptItem[]; open: OpenReviewFile } | null>(null);
export function ReviewRange({ repository, children }: { repository: string; children: React.ReactNode }) {
  const [mode, change] = useState("Uncommitted");
  return (
    <div className="review-range">
      <div className="wb-bar">
        <label>
          Compare{" "}
          <select value={mode} onChange={(e) => change(e.target.value)}>
            {["Uncommitted", "Turn", "Branch", "Commits"].map((x) => (
              <option key={x}>{x}</option>
            ))}
          </select>
        </label>
      </div>
      {mode === "Uncommitted" ? (
        children
      ) : mode === "Turn" ? (
        <Turn />
      ) : (
        <Range key={mode} repo={repository} branch={mode === "Branch"} />
      )}
    </div>
  );
}
function Turn() {
  const ctx = useContext(ReviewTurns);
  const [key, select] = useState("");
  const patches = ctx?.items.filter((x) => x.diffPreview || x.patchFiles?.length).reverse() ?? [];
  const patch = patches.find((p) => p.id === key) ?? patches[0];
  if (!patch) return <p>No turn patches in the attached session.</p>;
  return (
    <div className="wb-scroll">
      <select aria-label="Turn patch" value={patch.id} onChange={(e) => select(e.target.value)}>
        {patches.map((p) => (
          <option key={p.id} value={p.id}>
            {p.timestamp} · {p.patchRunId?.slice(0, 8)} · {p.patchFiles?.length ?? "?"} files
          </option>
        ))}
      </select>
      <PatchReview
        label="Turn preview"
        source={patch.diffPreview}
        runId={patch.patchRunId}
        files={patch.patchFiles}
        onOpenFile={ctx?.open}
      />
    </div>
  );
}
function Range({ repo, branch }: { repo: string; branch: boolean }) {
  const [base, set] = useState(branch ? "main" : "");
  const [head, end] = useState("HEAD");
  const [diff, show] = useState<{ text: string; title: string }>();
  const [busy, wait] = useState(false);
  const [error, report] = useState("");
  async function compare() {
    wait(true);
    report("");
    show(undefined);
    try {
      const text = await project<string>(repo, "workspace_compare", { base, head: branch ? null : head });
      show({ text, title: base + (branch ? "..." : "..") + head });
    } catch (e) {
      report(String(e));
    } finally {
      wait(false);
    }
  }
  return (
    <div className="wb-scroll">
      <form
        className="context-tools"
        onSubmit={(e) => {
          e.preventDefault();
          void compare();
        }}
      >
        <input
          aria-label={branch ? "Base branch" : "Base commit"}
          placeholder={branch ? "main" : "Base commit"}
          value={base}
          onChange={(e) => set(e.target.value)}
        />
        {branch ? (
          "… HEAD"
        ) : (
          <input aria-label="Head commit" value={head} onChange={(e) => end(e.target.value)} />
        )}
        <button disabled={!base || !head || busy}>{busy ? "Comparing…" : "Compare"}</button>
      </form>
      {error && <p role="alert">{error}</p>}
      {diff &&
        (diff.text ? <PatchReview label={diff.title} source={diff.text} /> : <p>{diff.title} · No changes</p>)}
    </div>
  );
}
