import { useLayoutEffect, useState, type RefObject } from "react";
import { Undo2 } from "lucide-react";
import { canCloseWorkbench, guardEditor } from "../editorGuard.js";
import { saveChanges, type FileEdit } from "./refactor.js";

export function useFileRefresh(repository: string) {
  const [revision, set] = useState(0);
  const refresh = () => set(n => n + 1);
  useLayoutEffect(() => {
    const changed = (event: Event) => {
      if ((event as CustomEvent).detail?.repository === repository) refresh();
    };
    window.addEventListener("cody-files-changed", changed);
    return () => window.removeEventListener("cody-files-changed", changed);
  }, [repository]);
  return { revision, refresh };
}

export function useProjectEdits(repository: string, dirtyPaths?: RefObject<ReadonlySet<string>>) {
  const [previous, setPrevious] = useState<FileEdit[]>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [generation, setGeneration] = useState(0);
  useLayoutEffect(() => {
    if (busy) return guardEditor(() => setError("Wait for the project edit to finish."));
  }, [busy]);

  function conflicts(files: FileEdit[]) {
    return files.map(file => file.path).filter(path => dirtyPaths?.current.has(path));
  }

  async function write(files: FileEdit[], undo = false) {
    const blocked = conflicts(files);
    if (blocked.length) throw Error("Save or discard these drafts before applying project edits · " + blocked.join(", "));
    if (busy || !canCloseWorkbench()) throw Error("Save your current edit first.");
    setBusy(true);
    setError("");
    try {
      await saveChanges(repository, files);
      setPrevious(undo ? undefined : files.map(file => ({ ...file, expected: file.text, text: file.expected })));
      setGeneration(i => i + 1);
      window.dispatchEvent(new CustomEvent("cody-files-changed", { detail: { repository } }));
    } finally {
      setBusy(false);
    }
  }

  const undo = previous && <button type="button" className="wb-icon" aria-label="Undo project edit" disabled={busy}
    title={"Undo last refactor across " + previous.length + " files"} onClick={() => void write(previous, true).catch(e => setError(String(e)))}>
    <Undo2 size={15}/>
  </button>;
  const notice = error && <div className="wb-message" role="alert">{error} <button type="button" onClick={() => setError("")}>Dismiss</button></div>;
  return { busy, undo, write, notice, generation, conflicts };
}
