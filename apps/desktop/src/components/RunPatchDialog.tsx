import { useRef } from "react";
import { useFocusTrap } from "../useFocusTrap.js";
import { isReviewablePath } from "../patchReview.js";
import type { TranscriptItem } from "../types.js";
import { PatchContent, type ReadArtifact, type SaveArtifact } from "./ArtifactActions.js";

export interface PatchLink { path: string; line?: number; patch: TranscriptItem }

// The daemon's default sibling layout identifies a link, never a filesystem
// permission. Only show paths recorded by PatchProposed for this exact turn.
export function resolvePatchLink(items: TranscriptItem[], repository: string, runId: string, file: string, line?: number): PatchLink | undefined {
  const canonical = (path: string) => path.replace(/^\/private\/(tmp|var)\//, "/$1/");
  const root = canonical(repository).replace(/\/$/, "");
  const split = root.lastIndexOf("/");
  const short = runId.replaceAll("-", "").slice(-12);
  const prefix = root.slice(0, split) + "/codypendent-worktrees/" + root.slice(split + 1) + "/run-" + short + "/";
  const absolute = canonical(file);
  if (!absolute.startsWith(prefix)) return;
  const path = absolute.slice(prefix.length);
  if (!isReviewablePath(path)) return;
  for (let i = items.length - 1; i >= 0; i--) {
    const patch = items[i];
    if (patch.patchRunId === runId && patch.patchFiles?.includes(path)) return { patch, path, line };
  }
}

export function RunPatchDialog({ link, onClose, onRead, onSave }: {
  link: PatchLink; onClose: () => void; onRead?: ReadArtifact; onSave?: SaveArtifact;
}) {
  const ref = useRef<HTMLDivElement>(null);
  useFocusTrap(ref, { active: true, onEscape: onClose });
  const { patch, path, line } = link;
  return <div className="run-patch-backdrop">
    <div className="run-patch-dialog" ref={ref} role="dialog" aria-modal="true" aria-label="Proposed change">
      <header><strong>{path}{line ? ":" + line : ""}</strong>
        <button type="button" onClick={onClose}>Close</button></header>
      <PatchContent preview={patch.diffPreview} runId={patch.patchRunId} artifact={patch.artifact}
        onRead={onRead} onSave={onSave} location={link} />
    </div>
  </div>;
}
