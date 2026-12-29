import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { requirePageKey } from "../pageKey.js";
import { offsetAt } from "./suggestions.js";
import type { Problem } from "./client.js";
import type { Selection, FileEdit } from "./refactor.js";

type Task = "complete" | "edit" | "fix";
interface Props {
  task: Task;
  repository: string;
  selection: Selection;
  instruction: string;
  busy: boolean;
  handle: (action: () => Promise<void>) => void;
  propose: (files: FileEdit[]) => void;
}

export function problemLine(source: Selection, problem: Problem): Selection {
  const from = offsetAt(source.value, { line: problem.line, character: 0 });
  const end = source.value.indexOf("\n", from);
  return { ...source, from, to: end === -1 ? source.value.length : end };
}

// Bound the context on UTF-16 boundaries so an emoji at the limit survives IPC.
export function context({ from, to, value, path }: Selection) {
  let start = Math.max(0, from - 4096);
  let end = Math.min(value.length, to + 2048);
  if (/[\uDC00-\uDFFF]/.test(value.charAt(start))) start++;
  if (/[\uDC00-\uDFFF]/.test(value.charAt(end))) end--;
  return {
    before: value.slice(start, from), after: value.slice(to, end),
    selected: value.slice(from, to), language: path.match(/\.([\w+-]{1,32})$/)?.[1] ?? "text",
  };
}

export async function localReplacement(repository: string, model: string, selection: Selection, task: Task, instruction: string) {
  const reply = await invoke<string>("editor_suggest", {
    pageKey: requirePageKey(), repository, request: { model, task, instruction, ...context(selection) },
  });
  const result = reply.replace(/\r\n?/g, "\n");
  const replacement = result.match(/^\x60{3}[^\n]*\n([\s\S]*?)\n\x60{3}\s*$/)?.[1] ?? result;
  if (!replacement.trim()) throw Error("The local model returned an empty suggestion.");
  return replacement;
}

export function LocalAssistant({ task, repository, selection, instruction, busy, handle, propose }: Props) {
  const [models, setModels] = useState<string[]>();
  const [model, choose] = useState("");
  const [error, setError] = useState("");
  const { from, to, value, path } = selection;
  useEffect(() => {
    let live = true;
    async function list() {
      try {
        const items = await invoke<string[]>("editor_models", { pageKey: requirePageKey() });
        if (!live) return;
        setModels(items ?? []);
        choose(items?.[0] ?? "");
      } catch (e) { if (live) setError(String(e)); }
    }
    void list();
    return () => { live = false; };
  }, []);
  async function suggest() {
    const replacement = await localReplacement(repository, model, selection, task, instruction);
    const text = value.slice(0, from) + replacement + value.slice(to);
    if (new TextEncoder().encode(text).length > 524288) throw Error("The suggestion exceeds the editor size limit.");
    propose([{ expected: value, text, path }]);
  }
  if (task === "complete" && from !== to) return <p>Place the cursor where you want to insert a completion.</p>;
  if (to - from > 16384 || (task === "edit" && from === to)) return null;
  if (error) return <p role="alert">{error}</p>;
  if (!models) return <p role="status">Checking configured models…</p>;
  if (!models.length) return <p>For local suggestions, add a keyless loopback model in Models, such as Ollama at http://localhost:11434/v1.</p>;
  return <div className="ide-local-model">
    <label>Local model <select aria-label="Local model" disabled={busy} value={model} onChange={e => choose(e.target.value)}>
      {models.map(id => <option key={id} value={id}>{id}</option>)}
    </select></label>
    <button type="button" autoFocus={task === "complete"} disabled={busy || !model || (task === "edit" && !instruction.trim())} onClick={() => handle(suggest)}>
      {{ complete: "Suggest completion", edit: "Suggest edit", fix: "Suggest fix" }[task]}
    </button>
    <small>Uses the selection and up to 6,144 surrounding characters.</small>
  </div>;
}
