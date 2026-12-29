import { ReviewRange } from "./ReviewRange.js";
import { LineNote } from "../ContextShelf.js";
import { useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { GitReviews } from "./GitReviews.js";
import { BranchPanel } from "./Branches.js";
import { HunkActions } from "./HunkActions.js";
import { canCloseWorkbench } from "./editorGuard.js";
import { filesChanged } from "./reviewIO.js";
import "./review.css";
import { FileGlyph } from "./FileIcon.js";
import { requirePageKey } from "./pageKey.js";
import { ChevronDown, ChevronRight, GitCompareArrows, GitPullRequestClosed } from "lucide-react";
import { parsePatchReview, type ReviewFile, type ReviewLine } from "../../patchReview.js";
import { Message, Name, Refresh, Source, useWorkspace, type Preview, type RequestContext, type WorkspaceProps } from "./workspace.js";

interface Change { path: string; status: string; staged: boolean }
const labels: Record<string, string> = {
  A: "Added", D: "Deleted", M: "Modified", T: "Type changed", U: "Unmerged", "?": "Untracked",
};

interface Props extends WorkspaceProps { onOpenFile?: (path: string, line: number) => void; readOnly?: boolean; onAsk?: (text: string) => void }
interface ChangesContext extends RequestContext {
  readOnly?: boolean;
  onAsk?: Props["onAsk"];
  split: boolean;
  refresh: () => void;
}

type Sides = [ReviewLine | undefined, ReviewLine | undefined];

function pairLines(lines: ReviewLine[]) {
  const rows: Sides[] = [];
  let additions = 0;
  for (const line of lines) {
    if (line.kind === "deletion") rows.push([line, undefined]);
    else if (line.kind === "addition") {
      if (additions < rows.length) rows[additions][1] = line;
      else rows.push([undefined, line]);
      additions++;
    } else {
      rows.push([line, line]);
      additions = rows.length;
    }
  }
  return rows;
}

function SplitLines({ lines, path }: { lines: ReviewLine[]; path:string }) {
  return pairLines(lines).map((sides, row) =>
    <div className="wb-sides" key={row}>
      {sides.map((line, index) => <div key={index} className={"wb-line " + (line?.kind ?? "blank")}>
        <span className="wb-number">{index ? line?.newLine : line?.oldLine}</span>
        <code>{line && <LineNote path={path} line={index?line.newLine:line.oldLine} side={index?"after":"before"} text={line.text}/>}{line?.text}</code>
      </div>)}
    </div>);
}

function Hunks({ file, context, change, expected }: {
  file: ReviewFile; context: ChangesContext; change: Change; expected?: string;
}) {
  const { split, refresh, repository, onAsk } = context;
  const [limit, setLimit] = useState(500);
  if (!file.hunks.length) {
    return <Message>{file.status === "binary" ? "Binary file" : file.metadata.join(" · ") || "Empty file"}</Message>;
  }
  let remaining = limit;
  const blocks = file.hunks.map((hunk, index) => {
    const visible = Math.max(remaining, 0);
    remaining -= hunk.lines.length;
    if (!visible) return null;
    return <div key={index}>
      <div className="wb-hunk">{hunk.header}</div>
      {expected && visible >= hunk.lines.length && <HunkActions repository={repository} change={change} expected={expected}
        hunk={hunk} index={index} refresh={refresh} onAsk={onAsk} />}
      {split ? <SplitLines path={file.path} lines={hunk.lines.slice(0, visible)} /> : hunk.lines.slice(0, visible).map((line, i) =>
        <div className={"wb-line " + line.kind} key={i}>
          <span className="wb-number">{line.oldLine}</span>
          <span className="wb-number">{line.newLine}</span>
          <span className="wb-sign">{line.kind === "addition" ? "+" : line.kind === "deletion" ? "−" : ""}</span>
          <code><LineNote path={file.path} line={line.newLine??line.oldLine} side={line.newLine?"after":"before"} text={line.text}/>{line.text}</code>
        </div>
      )}
    </div>;
  });
  return <>
    <div className="wb-stats" aria-label={file.additions + " additions, " + file.deletions + " deletions"}>
      <span>+{file.additions}</span> <span>−{file.deletions}</span>
    </div>
    <div className={split ? "wb-code wb-side-code" : "wb-code"}>{blocks}</div>
    {remaining < 0 && <button type="button" className="wb-more" onClick={() => setLimit(limit + 500)}>Show more changes</button>}
  </>;
}

type Mutation = "stage" | "unstage" | "revert";

function ChangeActions({ context, change, expected }: {
  context: ChangesContext; change: Change; expected: string;
}) {
  const [confirm, setConfirm] = useState<string>();
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const { path, staged, status } = change;
  if (!(staged ? ["M", "D", "A"] : ["M", "D", "?"]).includes(status)) return null;
  const submit = async (action: Mutation) => {
    if (action === "revert" && !canCloseWorkbench()) { setError("Finish editing before reverting."); return; }
    setBusy(true);
    setError("");
    const request = { action, path, status, expected, confirmed: action === "revert" && confirm === expected };
    try {
      await invoke("workspace_git_action", { pageKey: requirePageKey(), repository: context.repository, request });
      if (action === "revert") filesChanged(context.repository);
      context.refresh();
    } catch (reason) {
      setError(String(reason));
    } finally {
      setConfirm(undefined);
      setBusy(false);
    }
  };
  return <div className="wb-change-actions">
    {confirm === expected ? <div role="group" aria-label="Confirm revert">
      <p>Discard all unstaged changes to <bdi>{path}</bdi> and restore the staged version? This cannot be undone.</p>
      <div className="wb-actions-row">
        <button type="button" disabled={busy} onClick={() => setConfirm(undefined)}>Cancel</button>
        <button type="button" className="wb-discard" disabled={busy} onClick={() => submit("revert")}>Confirm revert</button>
      </div>
    </div> : <div className="wb-actions-row">
      {!staged && status !== "?" && <button type="button" disabled={busy} onClick={() => setConfirm(expected)}>Revert…</button>}
      <button type="button" disabled={busy} onClick={() => submit(staged ? "unstage" : "stage")}>{staged ? "Unstage" : "Stage"}</button>
    </div>}
    {error && <Message error>{error}</Message>}
  </div>;
}

function FileDiff({ context, change }: { context: ChangesContext; change: Change }) {
  const isNew = change.status === "?";
  const { data, error } = useWorkspace<string | Preview>(
    context, isNew ? "workspace_read_file" : "workspace_diff", change.path, isNew ? undefined : change.staged,
  );
  const patch = useMemo(() => typeof data === "string" ? parsePatchReview(data) : null, [data]);
  if (error) return <Message error>{error}</Message>;
  if (data === undefined) return <Message>Reading changes…</Message>;
  if (typeof data !== "string") return <>
    {!context.readOnly && !data.truncated && <ChangeActions context={context} change={change} expected={data.text} />}
    <Source preview={data} added />
  </>;
  if (!patch?.files.length) return <Message>{patch?.notice ?? "No changes remain. Refresh to update the list."}</Message>;
  return <>
    {!context.readOnly && !patch.notice && <ChangeActions context={context} change={change} expected={data} />}
    {patch.files.map((file, index) => <Hunks file={file} context={context} change={change}
      expected={context.readOnly || patch.notice || patch.files.length !== 1 ? undefined : data} key={index} />)}
    {patch.notice && <Message>{patch.notice}</Message>}
  </>;
}

function ChangeRow({ context, change }: { context: ChangesContext; change: Change }) {
  const [expanded, setExpanded] = useState(false);
  const Chevron = expanded ? ChevronDown : ChevronRight;
  return <li className="wb-change">
    <button type="button" className="wb-row" aria-expanded={expanded} onClick={() => setExpanded(!expanded)}>
      <Chevron size={14} aria-hidden />
      <FileGlyph path={change.path} />
      <Name path={change.path} />
      <span className="wb-status" data-kind={change.status} title={labels[change.status]} aria-label={labels[change.status]}>
        {change.status}
      </span>
    </button>
    {expanded && <div className="wb-patch" tabIndex={0} role="region" aria-label={"Changes in " + change.path}>
      <FileDiff context={context} change={change} />
    </div>}
  </li>;
}

function Group({ context, title, entries }: { context: ChangesContext; title: string; entries: Change[] }) {
  if (!entries.length) return null;
  return <section className="wb-group" aria-label={title}>
    <h3>{title} <span>{entries.length}</span></h3>
    <ul>{entries.map((change) => <ChangeRow key={change.path} context={context} change={change} />)}</ul>
  </section>;
}

function ChangeList({ repository, active, onAsk, onOpenFile, readOnly }: Props & { repository: string }) {
  const [branches, setBranches] = useState(false);
  const [reviews, setReviews] = useState(false);
  const [revision, setRevision] = useState(0);
  const [split, setSplit] = useState(false);
  useEffect(() => {
    const refresh = (event: Event) => {
      if ((event as CustomEvent).detail?.repository === repository) setRevision(value => value + 1);
    };
    window.addEventListener("cody-files-changed", refresh);
    return () => window.removeEventListener("cody-files-changed", refresh);
  }, [repository]);
  const context = { repository, active, revision, live: true, split, onAsk, readOnly, refresh: () => setRevision(value => value + 1) };
  const { data, error } = useWorkspace<Change[]>(context, "workspace_changes");
  const count = new Set(data?.map((change) => change.path)).size;
  return <div className="wb-files">
    <div className="wb-bar">
      <GitCompareArrows size={15} aria-hidden />
      <span className="wb-title">{data ? count === 1 ? "1 file changed" : count + " files changed" : "Working tree"}</span>
      {!readOnly && <button type="button" aria-pressed={branches} onClick={() => setBranches(value => !value)}>Branches</button>}
      {!readOnly && <button className="wb-review-toggle" type="button" aria-pressed={reviews} onClick={() => setReviews(value => !value)}>Reviews</button>}
      <button type="button" aria-label="Split diff" aria-pressed={split} onClick={() => setSplit(!split)}>
        {split ? "Unified" : "Split"}
      </button>
      <Refresh label="Refresh changes" onClick={context.refresh} />
    </div>
    <ReviewRange repository={repository}><div className="wb-scroll">
      {!readOnly && reviews && <GitReviews repository={repository} onOpenFile={onOpenFile} />}
      {!readOnly && branches && <BranchPanel repository={repository} active={active} revision={revision} />}
      {error ? <Message error>{error}</Message> : !data ? <Message>Checking for changes…</Message> :
        data.length === 0 ? <div className="wb-clean"><GitPullRequestClosed size={22} aria-hidden /><Message>Working tree clean</Message></div> : <>
          <Group context={context} title="Staged" entries={data.filter((entry) => entry.staged)} />
          <Group context={context} title="Unstaged" entries={data.filter((entry) => !entry.staged && entry.status !== "?")} />
          <Group context={context} title="Untracked" entries={data.filter((entry) => entry.status === "?")} />
        </>}
    </div></ReviewRange>
  </div>;
}

export function Changes({ repository, ...props }: Props) {
  return <section className="wb-workspace" aria-label="Changes">
    {repository
      ? <ChangeList key={repository} repository={repository} {...props} />
      : <Message>Choose a repository to review changes.</Message>}
  </section>;
}
