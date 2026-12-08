import { useEffect, useRef, useState } from "react";
import { useFocusTrap } from "../useFocusTrap.js";
import { modelLabel } from "../modelPresentation.js";
import { describeError, type LocalConfigClient, type ModelRow } from "./localConfig.js";
import "./ModelContextDialog.css";

export function ModelContextDialog({ model, client, onSaved, onClose }: {
  model: ModelRow;
  client: Pick<LocalConfigClient, "setModelContext">;
  onSaved: () => Promise<void>;
  onClose: () => void;
}) {
  const [value, setValue] = useState(model.context_tokens?.toString() ?? "");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const dialog = useRef<HTMLFormElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const mounted = useRef(true);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
  useFocusTrap(dialog, { active: true, initialFocus: input, onEscape: () => { if (!busy) onClose(); } });
  const save = async (event: React.FormEvent) => {
    event.preventDefault();
    if (busy) return;
    const tokens = Number(value);
    if (!value.trim() || !Number.isSafeInteger(tokens) || tokens < 1 || tokens > 2_000_000) {
      setError("Enter a whole number from 1 to 2,000,000 tokens.");
      return;
    }
    if (!client.setModelContext) { setError("Context settings are unavailable."); return; }
    setBusy(true); setError(null);
    try {
      const saved = await client.setModelContext(model.id, tokens);
      if (!mounted.current) return;
      if (saved !== tokens) throw new Error("The saved context differs from the requested value. Reload the model settings.");
      await onSaved();
      if (mounted.current) onClose();
    } catch (failure) {
      if (mounted.current) setError(describeError(failure));
    } finally {
      if (mounted.current) setBusy(false);
    }
  };
  return <div className="model-context-backdrop">
    <form ref={dialog} className="model-context-dialog" role="dialog" aria-modal="true"
      aria-label={`Context length for ${modelLabel(model.id)}`} onSubmit={event => void save(event)} noValidate>
      <h3>Context length</h3>
      <p>{modelLabel(model.id)}</p>
      <label>Context length (tokens)
        <input ref={input} type="number" inputMode="numeric" min="1" max="2000000" step="1"
          value={value} disabled={busy} onChange={event => setValue(event.target.value)} />
      </label>
      <p>New runs use this setting. Current runs keep their context length.</p>
      {error && <p role="alert">{error}</p>}
      <footer>
        <button type="button" disabled={busy} onClick={onClose}>Cancel</button>
        <button type="submit" disabled={busy}>{busy ? "Saving…" : "Save context"}</button>
      </footer>
    </form>
  </div>;
}
