import { useState } from "react";

export interface ReviewFile { path: string; hunks: string[] }
export type Selection = { base: string; skip: Record<number, number[]> };

interface Props {
  files: ReviewFile[];
  base: string;
  busy: boolean;
  selection?: Selection;
  update: (selection?: Selection) => void;
}

function toggle(excluded: number[] | undefined, index: number, size: number) {
  const hidden = new Set(excluded?.length === 0 ? Array.from({ length: size }, (_, i) => i) : excluded);
  if (hidden.has(index)) hidden.delete(index);
  else hidden.add(index);
  if (!hidden.size) return undefined;
  return hidden.size === size ? [] : [...hidden];
}

export function ReviewSelection({ files, base, selection, busy, update }: Props) {
  const [error, setError] = useState("");
  const skip = selection?.skip ?? {};
  if (!files?.length || files.length === 1 && !files[0].hunks.length) return null;
  function change(file: number, next?: number[]) {
    const copy = { ...skip };
    if (next) copy[file] = next;
    else delete copy[file];
    if (files.every((_, i) => copy[i]?.length === 0)) return setError("Keep at least one change in the patch.");
    setError("");
    update(Object.keys(copy).length ? { base, skip: copy } : undefined);
  }
  return <details className="ag-selection">
    <summary>Select files and hunks</summary>
    <p>Each change refreshes the patch and requires new tests. The original agent patches stay intact.</p>
    {error && <p role="alert" className="ag-error">{error}</p>}
    {files.map(({ path, hunks }, i) => {
      const selected = skip[i]?.length !== 0;
      return <fieldset key={path} disabled={busy}>
        <label><input type="checkbox" checked={selected} ref={el => { if (el) el.indeterminate = !!skip[i]?.length; }}
          onChange={e => change(i, e.target.checked ? undefined : [])} /> <bdi>{path}</bdi></label>
        {hunks.map((text, j) => <label key={j}>
          <input type="checkbox" aria-label={"Include hunk " + (j + 1) + " in " + path}
            checked={selected && !skip[i]?.includes(j)} onChange={() => change(i, toggle(skip[i], j, hunks.length))} />
          <code>{text}</code>
        </label>)}
      </fieldset>;
    })}
    {selection && <button type="button" className="ag-btn" disabled={busy} onClick={() => update()}>Include all changes</button>}
  </details>;
}
