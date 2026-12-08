import { useEffect, useMemo, useRef, useState } from "react";
import { Check, ChevronDown, Cpu, Search, X } from "lucide-react";
import { HOSTED_AUTO_DESCRIPTION, HOSTED_AUTO_MODEL_ID, HOSTED_CRITIQUE_DESCRIPTION, HOSTED_CRITIQUE_MODEL_ID, modelLabel, modelProviderLabel } from "../modelPresentation.js";
import { useFocusTrap } from "../useFocusTrap.js";
import { describeError, localConfigClient, type LocalConfigClient, type ModelsView } from "./localConfig.js";
import "./RunModelPicker.css";

type ModelClient = Pick<LocalConfigClient, "listModels" | "setRunModel">;

interface Props {
  label: string;
  client?: ModelClient;
  onPinned: (model: string | null) => void;
  onManage: () => void;
  catalogRevision?: number;
  discoveryPending?: boolean;
}

export function RunModelPicker({ label, client = localConfigClient, onPinned, onManage, catalogRevision, discoveryPending }: Props) {
  const [open, setOpen] = useState(false);
  return <>
    <button type="button" className="composer-config composer-model" aria-haspopup="dialog" aria-expanded={open}
      onClick={() => setOpen(true)} title="Choose the model for your next run">
      <Cpu size={14} aria-hidden="true" /><span>{label}</span><ChevronDown size={12} aria-hidden="true" />
    </button>
    {open && <ModelChoices client={client} onPinned={onPinned} onClose={() => setOpen(false)}
      catalogRevision={catalogRevision} discoveryPending={discoveryPending}
      onManage={() => { setOpen(false); onManage(); }} />}
  </>;
}

function ModelChoices({ client, onPinned, onClose, onManage, catalogRevision = 0, discoveryPending = false }: Omit<Props, "label" | "client"> & { client: ModelClient; onClose: () => void }) {
  const [view, setView] = useState<ModelsView | null>(null);
  const [query, setQuery] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [readError, setReadError] = useState<string | null>(null);
  const [reading, setReading] = useState(true);
  const [saving, setSaving] = useState(false);
  const dialog = useRef<HTMLDivElement>(null);
  const search = useRef<HTMLInputElement>(null);
  useFocusTrap(dialog, { active: true, initialFocus: search, onEscape: () => { if (!saving) onClose(); } });
  useEffect(() => {
    let current = true;
    setReading(true);
    void client.listModels().then(value => { if (current) { setView(value); setReadError(null); } })
      .catch(reason => { if (current) setReadError(describeError(reason)); })
      .finally(() => { if (current) setReading(false); });
    return () => { current = false; };
  }, [client, catalogRevision]);
  const terms = useMemo(() => query.trim().toLocaleLowerCase().split(/\s+/).filter(Boolean), [query]);
  const hostedAutoMatches = terms.every(term => "hosted auto hosted-auto".includes(term));
  const critique = view?.hosted_critique;
  const hostedCritiqueMatches = !!critique && terms.every(term => "hosted critique hosted-critique".includes(term));
  const critiqueReady = critique?.state === "unverified" || critique?.state === "ready";
  const matches = useMemo(() => {
    return [...(view?.models ?? [])].sort((a, b) => Number(b.id === view?.pinned) - Number(a.id === view?.pinned))
      .filter(row => {
        const text = [row.id, row.model, modelLabel(row.id), modelProviderLabel(row.id, row.provider_id, row.provider)].join(" ").toLocaleLowerCase();
        return terms.every(term => text.includes(term));
      });
  }, [view, terms]);
  const pin = async (id: string | null) => {
    if (saving) return;
    setSaving(true); setError(null);
    try {
      await client.setRunModel(id);
      onPinned(id); onClose();
    } catch (reason) {
      setError(describeError(reason)); setSaving(false);
    }
  };
  const choices = matches.slice(0, 60);
  const matchingIds = choices.map(row => row.id);
  if (hostedAutoMatches) matchingIds.push(HOSTED_AUTO_MODEL_ID);
  if (hostedCritiqueMatches && critiqueReady) matchingIds.push(HOSTED_CRITIQUE_MODEL_ID);
  const soleMatch = matchingIds.length === 1 && terms.length > 0 ? matchingIds[0] : undefined;
  return <div className="run-model-backdrop" onMouseDown={event => { if (event.target === event.currentTarget && !saving) onClose(); }}>
    <div className="run-model-dialog" ref={dialog} role="dialog" aria-modal="true" aria-label="Choose run model">
      <header><strong>Model for your next run</strong><button type="button" onClick={onClose} disabled={saving} aria-label="Close model picker"><X size={16} /></button></header>
      <label className="run-model-search"><Search size={16} aria-hidden="true" />
        <input ref={search} type="search" aria-label="Find a model" placeholder="Search models and providers…"
          value={query} disabled={saving} onChange={event => setQuery(event.target.value)}
          onKeyDown={event => {
            if (event.nativeEvent.isComposing) return;
            if (event.key === "ArrowDown") { event.preventDefault(); dialog.current?.querySelector<HTMLButtonElement>("[data-model-choice]")?.focus(); }
            if (event.key === "Enter" && view && soleMatch) { event.preventDefault(); void pin(soleMatch); }
          }} />
      </label>
      {error && <p role="alert">Could not choose model: {error}</p>}
      {readError && <p role="alert">Could not read configured models: {readError}{view && " Showing the last loaded models."}</p>}
      {view !== null && reading && <p role="status">Updating available models…</p>}
      {discoveryPending && <p role="status">Finding models and agents… Available models can be used now.</p>}
      {view === null ? !readError && <p role="status">Reading configured models…</p> : <>
        {view.warnings.map(warning => <p role="status" key={warning}>{warning}</p>)}
        <div className="run-model-choices" aria-label="Run model options">
          <button type="button" disabled={saving} aria-pressed={view.pinned === null} onClick={() => void pin(null)}>
            <span>Automatic selection<small>Let the daemon choose from configured models</small></span>{view.pinned === null && <Check size={16} aria-hidden="true" />}
          </button>
          {hostedAutoMatches && <button type="button" data-model-choice disabled={saving}
            aria-label="Hosted Auto" aria-pressed={view.pinned === HOSTED_AUTO_MODEL_ID} onClick={() => void pin(HOSTED_AUTO_MODEL_ID)}>
            <span>Hosted Auto<small>{HOSTED_AUTO_DESCRIPTION}</small></span>
            {view.pinned === HOSTED_AUTO_MODEL_ID && <Check size={16} aria-hidden="true" />}
          </button>}
          {hostedCritiqueMatches && <button type="button" data-model-choice disabled={saving || !critiqueReady}
            aria-label="Hosted Critique" aria-pressed={view.pinned === HOSTED_CRITIQUE_MODEL_ID}
            onClick={() => void pin(HOSTED_CRITIQUE_MODEL_ID)}>
            <span>Hosted Critique<small>{critiqueReady ? HOSTED_CRITIQUE_DESCRIPTION : critique?.detail}</small></span>
            {view.pinned === HOSTED_CRITIQUE_MODEL_ID && <Check size={16} aria-hidden="true" />}
          </button>}
          {choices.map(row => <button key={row.id} type="button" data-model-choice disabled={saving}
            title={row.id} aria-label={`Use ${modelLabel(row.id)}`} aria-pressed={view.pinned === row.id} onClick={() => void pin(row.id)}>
            <span>{modelLabel(row.id)}<small>{modelProviderLabel(row.id, row.provider_id, row.provider)}</small></span>
            {view.pinned === row.id && <Check size={16} aria-hidden="true" />}
          </button>)}
          {!matches.length && !hostedCritiqueMatches && (!terms.length || !hostedAutoMatches) && <p>{view.models.length ? "No models match this search." : discoveryPending
            ? "Available models will appear here as they are found." : "No models configured. Open Manage models to add one."}</p>}
        </div>
        {matches.length > choices.length && <p role="status">Showing {choices.length} of {matches.length} matches. Search to narrow the list.</p>}
      </>}
      <footer><span>{saving ? "Saving selection…" : "Replies keep the model recorded by the daemon."}</span>
        <button type="button" disabled={saving} onClick={onManage}>Manage models</button></footer>
    </div>
  </div>;
}
