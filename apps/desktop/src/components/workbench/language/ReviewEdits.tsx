import { useMemo, useState } from "react";
import { PatchReview } from "../../PatchReview.js";
import type { EditChoice } from "./client.js";
import type { FileEdit } from "./refactor.js";

export interface Review {
  files: FileEdit[];
  patch: string;
  choice?: EditChoice;
  rename?: { from: string; to: string };
}

interface Props {
  review: Review;
  busy: boolean;
  commit: () => void;
  back: () => void;
  local: boolean;
  dirty: boolean;
  blocked: string[];
}

// A text match can also be another scope or a comment. Surface it for human
// review without claiming a language-level collision or rewriting references.
function namesInUse({ files, rename }: Review) {
  if (!rename) return [];
  const matches: string[] = [];
  for (const { path, expected } of files) {
    if (!expected.includes(rename.to)) continue;
    for (const token of expected.matchAll(/[\p{ID_Continue}$]+/gu)) {
      if (token[0] !== rename.to) continue;
      const line = expected.slice(0, token.index).split("\n").length;
      matches.push(path + ":" + line);
      break;
    }
  }
  return matches;
}

function Impact({ review }: { review: Review }) {
  const { choice, rename, files } = review;
  if (!choice) return null;
  const count = files.reduce((sum, file) => sum + choice.files[file.path].length, 0);
  return <div className="ide-edit-impact">
    <strong>{rename ? <><code>{rename.from}</code> → <code>{rename.to}</code></> : choice.title}</strong>
    <span>{count} {count === 1 ? "edit" : "edits"} in {files.length} {files.length === 1 ? "file" : "files"}</span>
    {files.length > 1 && <small>All affected files are saved together. You can undo the edit in Files.</small>}
  </div>;
}

export function ReviewEdits({ review, busy, commit, back, local, dirty, blocked }: Props) {
  const existing = useMemo(() => namesInUse(review), [review]);
  const [checked, confirm] = useState(false);
  const needsSave = !local && (dirty || blocked.length > 0);
  const requiresCheck = existing.length > 0 && !checked;
  return <>
    <Impact review={review} />
    {existing.length > 0 && <div className="ide-name-check">
      <p>The new name already appears in {existing.join(", ")}. Check for a naming conflict.</p>
      <label><input type="checkbox" checked={checked} disabled={busy} onChange={event => confirm(event.target.checked)} />
        I reviewed the existing name</label>
    </div>}
    <PatchReview source={review.patch} label="Proposed changes"/>
    {needsSave && <p role="alert">Save or discard unsaved drafts before applying this edit. {blocked.join(", ")}</p>}
    <footer>
      <button type="button" disabled={busy} onClick={back}>Back to action</button>
      <button type="button" disabled={busy || needsSave || requiresCheck} onClick={commit}>
        {local ? "Apply to draft" : "Save changes to " + review.files.length + (review.files.length === 1 ? " file" : " files")}
      </button>
    </footer>
  </>;
}
