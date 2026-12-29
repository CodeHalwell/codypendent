import { ArrowRight } from "lucide-react";
import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { requirePageKey } from "./pageKey.js";

interface Props {
  id: () => string | undefined;
  repository: string;
  sessionId?: string | null;
  onOpenSession?: (id: string) => void;
  resume: (session: string) => void;
}

export function TuiHandoff({ id, sessionId, repository, resume, onOpenSession }: Props) {
  const [notice, show] = useState("");
  const [confirm, setConfirm] = useState<string>();
  async function open() {
    try {
      const current = id();
      const selected = await invoke<string>("tui_session", { id: current, repository, pageKey: requirePageKey() });
      if (id() !== current) return;
      show("");
      onOpenSession?.(selected);
    } catch (err) {
      show(String(err));
    }
  }
  if (!onOpenSession) return null;
  if (confirm && sessionId === confirm)
    return (
      <div className="tui-transfer">
        <span>Restart the TUI on this chat? Unsent TUI input will be lost. Running jobs continue.</span>
        <button type="button" onClick={() => setConfirm(undefined)}>
          Cancel
        </button>
        <button type="button" onClick={() => resume(confirm)}>
          Restart on this chat
        </button>
      </div>
    );
  return (
    <div className="tui-transfer">
      <button
        type="button"
        disabled={!sessionId}
        aria-label="Continue desktop chat here"
        title="Resume the attached desktop chat in the TUI"
        onClick={() => sessionId && setConfirm(sessionId)}
      >
        Chat <ArrowRight size={13} aria-hidden="true" /> TUI
      </button>
      <button
        type="button"
        aria-label="Open TUI chat in desktop"
        title="Open the current TUI session in Chat"
        onClick={() => void open()}
      >
        TUI <ArrowRight size={13} aria-hidden="true" /> Chat
      </button>
      {notice && <span role="alert">{notice}</span>}
    </div>
  );
}
