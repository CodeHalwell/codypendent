import { useEffect, useState } from "react";
import { PatchReview } from "../PatchReview.js";
import { isReviewablePath } from "../../patchReview.js";
import { failure } from "./agentBatch.js";
import { canCloseWorkbench } from "./editorGuard.js";
import { project } from "./reviewIO.js";
import { Message } from "./workspace.js";
import "./gitReviews.css";

interface Origin { key: string; cli: "gh" | "glab" }
interface Row { number: number; sha: string | null; author?: string; draft?: boolean; title: string; source?: string; target?: string }
interface Comment { thread: string; author?: string; body: string; path?: string; line?: number; resolved?: boolean }
interface Detail {
  ci: { checks: { name: string; status: string }[]; limited: boolean } | null;
  threads: { notes: Comment[]; limited: boolean } | null;
  patch: { text: string; limited: boolean } | null;
}
type OpenFile = (path: string, line: number) => void;
interface Props { repository: string; onOpenFile?: OpenFile }

function Checks({ ci }: Pick<Detail, "ci">) {
  if (!ci) return <Message error>CI unavailable for this revision.</Message>;
  return <details open>
    <summary>CI · {ci.checks.length} reported</summary>
    {ci.limited && <Message>Some checks or commit statuses are unavailable.</Message>}
    {ci.checks.map(({ name, status }, index) =>
      <div className="git-check" key={index}><bdi>{name}</bdi><strong data-state={status}>{status}</strong></div>)}
  </details>;
}

function Discussion({ notes, open }: { notes: Comment[]; open?: OpenFile }) {
  const { path, line } = notes[0];
  return <>
    {path && (open && isReviewablePath(path) && line && line > 0
      ? <button type="button" onClick={() => open(path, line)}>Open local file · {path}:{line}</button>
      : <code>{path}</code>)}
    {notes.map((note, index) => <article key={index}>
      <strong>{note.author || "Reviewer"}</strong>{note.resolved && " · Resolved"}
      <p>{note.body}</p>
    </article>)}
  </>;
}

function Threads({ threads, open }: Pick<Detail, "threads"> & { open?: OpenFile }) {
  const [index, select] = useState(0);
  if (!threads) return <Message error>Review discussions unavailable.</Message>;
  const grouped = new Map<string, Comment[]>();
  for (const note of threads.notes) {
    const group = grouped.get(note.thread) ?? [];
    group.push(note);
    grouped.set(note.thread, group);
  }
  const groups = Array.from(grouped.values());
  if (!groups.length) return <Message>{threads.limited ? "No review comments in the first page." : "No inline review comments."}</Message>;
  return <section aria-label="Review discussions">
    <div className="branch-picker">
      <strong className="wb-title">Thread {index + 1} of {groups.length}</strong>
      <button type="button" disabled={index === 0} onClick={() => select(index - 1)}>Previous thread</button>
      <button type="button" disabled={index + 1 >= groups.length} onClick={() => select(index + 1)}>Next thread</button>
    </div>
    {threads.limited && <Message>Showing the first page, up to 100 comments.</Message>}
    <Discussion notes={groups[index]} open={open} />
  </section>;
}

function ReviewDetail({ result, onOpenFile }: { result: Detail; onOpenFile?: OpenFile }) {
  const open = onOpenFile && ((path: string, line: number) => {
    if (isReviewablePath(path) && canCloseWorkbench()) onOpenFile(path, line);
  });
  const { patch } = result;
  return <>
    <Checks ci={result.ci} />
    {open && <small>File links open the current checkout. Line numbers may differ.</small>}
    <Threads threads={result.threads} open={open} />
    {!patch && <Message error>Diff unavailable or too large to load.</Message>}
    {patch?.limited && <Message>Partial diff. Some files are omitted.</Message>}
    {patch?.text && <PatchReview source={patch.text} label="Provider diff"
      onOpenFile={open && (async (path, line) => open(path, line ?? 1))} />}
    {patch && !patch.text && !patch.limited && <Message>No file changes.</Message>}
  </>;
}

function Summaries({ rows, busy, prefix, choose }: {
  rows: Row[]; busy: boolean; prefix: string; choose: (row: Row) => void;
}) {
  if (!rows.length) return <Message>No open reviews on this page.</Message>;
  return <div className="git-review-list">
    {rows.map(row => <button type="button" key={row.number} disabled={busy || !row.sha} onClick={() => choose(row)}>
      <strong>{prefix}{row.number} {row.draft && "Draft · "}<bdi>{row.title}</bdi></strong>
      <small>{row.author} · <bdi>{row.source}</bdi> → <bdi>{row.target}</bdi> · {row.sha?.slice(0, 8) ?? "Head unavailable"}</small>
    </button>)}
  </div>;
}

function Provider({ repository, origin, onOpenFile }: Props & { origin: Origin }) {
  const [page, setPage] = useState(1);
  const [rows, setRows] = useState<Row[]>();
  const [selected, select] = useState<Row>();
  const [result, setResult] = useState<Detail>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const prefix = origin.cli === "gh" ? "#" : "!";
  const load = async (next: number, row?: Row) => {
    setBusy(true); setError(""); select(row); setResult(undefined);
    const expected = origin.key;
    try {
      if (row) {
        const request = { action: "detail", expected, number: row.number, sha: row.sha };
        setResult(await project<Detail>(repository, "git_reviews", { request }));
      } else {
        setRows(undefined); setPage(next);
        const request = { action: "list", expected, page: next };
        setRows((await project<{ rows: Row[] }>(repository, "git_reviews", { request })).rows);
      }
    } catch (error) { setError(failure(error)); }
    finally { setBusy(false); }
  };
  return <>
    <strong>{origin.key}</strong>
    <small>Read open {origin.cli === "gh" ? "pull" : "merge"} requests using your signed-in {origin.cli} CLI.</small>
    <div className="branch-picker">
      {selected && <button type="button" disabled={busy} onClick={() => { select(undefined); setError(""); setResult(undefined); }}>Back to list</button>}
      <button type="button" disabled={busy} onClick={() => load(page)}>{rows ? "Refresh reviews" : "Load reviews"}</button>
      {!selected && page > 1 && <button type="button" disabled={busy} onClick={() => load(page - 1)}>Previous page</button>}
      {!selected && rows?.length === 30 && <button type="button" disabled={busy} onClick={() => load(page + 1)}>Next page</button>}
    </div>
    {busy && <Message>Reading {origin.key}…</Message>}
    {error && <Message error>{error}</Message>}
    {!selected && rows && <Summaries rows={rows} busy={busy} choose={row => load(page, row)} prefix={prefix} />}
    {selected && <strong>{prefix}{selected.number} <bdi>{selected.title}</bdi> · {selected.sha?.slice(0, 8)}</strong>}
    {result && <ReviewDetail result={result} onOpenFile={onOpenFile} />}
  </>;
}

export function GitReviews(props: Props) {
  const [origin, setOrigin] = useState<Origin>();
  const [error, setError] = useState("");
  useEffect(() => {
    let current = true;
    void project<Origin>(props.repository, "git_reviews", { request: { action: "origin" } }).then(
      value => { if (current) setOrigin(value); },
      e => { if (current) setError(failure(e)); },
    );
    return () => { current = false; };
  }, [props.repository]);
  return <section aria-label="Remote reviews" className="branch-panel git-reviews">
    {error ? <Message error>{error}</Message> : origin
      ? <Provider {...props} origin={origin} />
      : <Message>Checking local Git origin…</Message>}
  </section>;
}
