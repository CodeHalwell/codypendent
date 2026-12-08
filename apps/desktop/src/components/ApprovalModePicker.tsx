import { useCallback, useEffect, useRef, useState } from "react";
import { ShieldCheck } from "lucide-react";
import { describeError, localConfigClient, type ApprovalMode, type ApprovalSettings, type LocalConfigClient } from "./localConfig.js";
import "./ApprovalModePicker.css";

type Client = Pick<LocalConfigClient, "approvalSettings" | "setApprovalMode">;
const settingsChanged = "codypendent:approval-settings-changed";

export function ApprovalModePicker({ client = localConfigClient, repository, sessionId }: { client?: Client; repository?: string; sessionId?: string | null }) {
  const [settings, setSettings] = useState<ApprovalSettings | null>(null);
  const [pending, setPending] = useState(true);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const generation = useRef(0);
  const mounted = useRef(false);
  const source = useRef({});
  const read = useCallback(async () => {
    const started = ++generation.current;
    setPending(true); setError(null);
    try {
      const value = await client.approvalSettings!(sessionId);
      if (generation.current === started) setSettings(value);
    } catch (failure) {
      if (generation.current === started) { setSettings(null); setError(describeError(failure)); }
    } finally {
      if (generation.current === started) setPending(false);
    }
  }, [client, sessionId]);
  const latestRead = useRef(read);
  latestRead.current = read;
  useEffect(() => {
    mounted.current = true;
    if (client.approvalSettings && client.setApprovalMode) void read();
    const refresh = (event: Event) => {
      if ((event as CustomEvent).detail !== source.current) void read();
    };
    window.addEventListener(settingsChanged, refresh);
    return () => { mounted.current = false; generation.current++; window.removeEventListener(settingsChanged, refresh); };
  }, [client, read, repository]);
  if (!client.approvalSettings || !client.setApprovalMode) return null;
  const change = async (mode: ApprovalMode) => {
    if (pending || saving) return;
    const started = ++generation.current;
    setPending(true); setSaving(true); setError(null);
    try {
      await client.setApprovalMode!(mode);
      // The save itself has no read-back: keep the chosen mode on screen even
      // if the verification read below fails, so a transient read error cannot
      // make a SUCCEEDED save look like "unavailable".
      if (generation.current !== started) return;
      setSettings({ ...(settings ?? { mode, reviewer_model: null }), mode });
      setError(null);
      const value = await client.approvalSettings!(sessionId);
      if (generation.current !== started) return;
      setSettings(value);
      if (value.mode !== mode) setError("This workspace requires manual approval.");
    } catch (failure) {
      if (generation.current === started) setError(describeError(failure));
    } finally {
      if (generation.current === started) setPending(false);
      else if (mounted.current) await latestRead.current();
      if (mounted.current) setSaving(false);
      window.dispatchEvent(new CustomEvent(settingsChanged, { detail: source.current }));
    }
  };
  return <div className="approval-mode-control">
    <label className="composer-config" title="Approvals for new runs. Auto reviews actions before they run and asks when unsure. Ask requests your approval.">
      <ShieldCheck size={14} aria-hidden="true" />
      <select aria-label="Tool approvals" value={settings?.mode ?? ""} disabled={pending || saving || !settings}
        onChange={event => void change(event.target.value as ApprovalMode)}>
        {!settings && <option value="">{pending ? "Reading approvals…" : "Approvals unavailable"}</option>}
        <option value="auto">Auto approvals</option>
        <option value="ask">Ask for approval</option>
      </select>
    </label>
    {error && <span className="approval-mode-error" role="status" title={error}>
      {settings ? error : "Approval settings unavailable."}{" "}
      <button type="button" disabled={pending || saving} onClick={() => void read()}>Retry approval settings</button>
    </span>}
  </div>;
}
