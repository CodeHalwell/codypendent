import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { CodeOptions } from "./IdeCode.js";
import { requirePageKey } from "./pageKey.js";
import type { Recovery } from "./useRecovery.js";

function Backups({ recovery }: { recovery: Recovery }) {
  const [forget, confirm] = useState(false);
  if (forget) return <div className="editor-forget">
    Delete this checkout’s saved recovery copies? Open drafts stay in memory.
    <button type="button" onClick={() => confirm(false)}>Keep copies</button>
    <button type="button" disabled={recovery.busy} onClick={() => { confirm(false); recovery.forget(); }}>Delete copies</button>
  </div>;
  return <>
    <label>
      <input type="checkbox" disabled={recovery.busy} checked={recovery.enabled}
        onChange={() => recovery.enabled ? confirm(true) : recovery.toggle()}/>
      Keep drafts and history
    </label>
    <small>Save local copies as plain text for this checkout. Hidden and sensitive filenames are excluded.</small>
    {recovery.error && <button type="button" onClick={() => confirm(true)}>Clear recovery data…</button>}
  </>;
}

function Predictions({ settings }: Pick<CodeOptions, "settings">) {
  const [models, set] = useState<string[]>();
  const [error, fail] = useState("");
  const { options, update } = settings;
  useEffect(() => {
    let current = true;
    async function load() {
      try {
        const result = await invoke<string[]>("editor_models", { pageKey: requirePageKey() });
        if (current) set(result ?? []);
      } catch (reason) { if (current) fail(String(reason)); }
    }
    void load();
    return () => { current = false; };
  }, []);
  return <>
    <label className="editor-prediction-model">Predict while typing
      <select aria-label="Predict while typing" value={options.predict ?? ""} onChange={e => update({ predict: e.target.value })}>
        <option value="">Off</option>
        {models?.map(model => <option value={model} key={model}>{model}</option>)}
      </select>
    </label>
    <small>{error || (models?.length === 0 ? "Add a keyless local model in Models to enable suggestions."
      : "Sends nearby code to the selected local model after a pause. This workspace session only.")}</small>
  </>;
}

export function EditingSettings({ ide }: { ide: CodeOptions }) {
  const { options, update } = ide.settings;
  return <>
    <hr/>
    <label><input type="checkbox" checked={!!options.direct} onChange={e => update({ direct: e.target.checked })}/>Open for editing</label>
    <label><input type="checkbox" checked={!!options.autosave} onChange={e => update({ autosave: e.target.checked })}/>Auto-save this session</label>
    <small>Save typed edits after a pause. Recovered and proposed edits need a manual save.</small>
    {ide.recovery && <Backups recovery={ide.recovery}/>}
    <Predictions settings={ide.settings}/>
  </>;
}
