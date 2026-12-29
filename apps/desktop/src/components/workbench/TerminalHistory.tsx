import { useEffect, useState } from "react";
import type { Terminal } from "@xterm/xterm";
import { attach } from "../ContextShelf.js";

// Plain text only. Restoring an ANSI stream into a live PTY can execute queries.
export function scrollback(term: Terminal) {
  const buffer = term.buffer.normal;
  const lines: string[] = [];
  for (let i = Math.max(0, buffer.length - 600); i < buffer.length; i++) {
    const row = buffer.getLine(i);
    if (!row) continue;
    const text = row.translateToString(true);
    if (row.isWrapped && lines.length) lines[lines.length - 1] += text;
    else lines.push(text);
  }
  return lines.join("\n").trimEnd().slice(-65536);
}
export function TerminalHistory({
  term,
  repository,
  shellId,
}: {
  term: Terminal;
  repository: string;
  shellId?: number;
}) {
  const key = "cody.shell.history." + JSON.stringify([repository, shellId]);
  const [saved, set] = useState(() => {
    try {
      return localStorage.getItem(key);
    } catch {
      return null;
    }
  });
  const [open, show] = useState(false);
  const [preview, view] = useState(saved);
  const [selected, select] = useState(false);
  const [error, report] = useState("");
  const enabled = saved !== null;
  useEffect(() => {
    const sub = term.onSelectionChange(() => select(term.hasSelection()));
    return () => sub.dispose();
  }, [term]);
  useEffect(() => {
    if (!enabled) return;
    let timer: ReturnType<typeof setTimeout> | undefined;
    function persist() {
      clearTimeout(timer);
      timer = undefined;
      try {
        if (localStorage.getItem(key) === null) return;
        const text = scrollback(term);
        if (!text) return;
        const combined = saved && !text.startsWith(saved) ? saved + "\n── Reconnected ──\n" + text : text;
        localStorage.setItem(key, combined.split("\n").slice(-600).join("\n").slice(-65536));
      } catch {
        report("History storage unavailable");
      }
    }
    const sub = term.onWriteParsed(() => {
      timer ??= setTimeout(persist, 1500);
    });
    window.addEventListener("pagehide", persist);
    return () => {
      if (timer && term.textarea?.isConnected) persist();
      clearTimeout(timer);
      sub.dispose();
      window.removeEventListener("pagehide", persist);
    };
  }, [enabled, key, term]);
  return (
    <>
      <button
        type="button"
        disabled={!selected}
        onMouseDown={(e) => e.preventDefault()}
        onClick={() => {
          const pos = term.getSelectionPosition();
          attach({
            kind: "Terminal",
            source: pos ? "Rows " + (pos.start.y + 1) + "–" + (pos.end.y + 1) : "Selection",
            text: term.getSelection(),
          });
        }}
      >
        + Attach
      </button>
      <button
        type="button"
        onClick={() => {
          show(!open);
          try {
            view(localStorage.getItem(key));
          } catch {
            report("History unavailable");
          }
        }}
      >
        History
      </button>
      {open && (
        <div className="shell-history">
          <button type="button" onClick={() => show(false)}>
            Close
          </button>
          <button
            type="button"
            onClick={() => {
              try {
                if (enabled) {
                  localStorage.removeItem(key);
                  set(null);
                  view(null);
                } else {
                  const text = scrollback(term);
                  localStorage.setItem(key, text);
                  set(text);
                  view(text);
                }
                report("");
              } catch {
                report("History storage unavailable");
              }
            }}
          >
            {enabled ? "Forget and stop saving" : "Save history on this device"}
          </button>
          <p>
            Opt in to keep the last 600 rows for this shell across reconnects. Output may contain secrets.
            Commands are never replayed.
          </p>
          {error}
          <pre>{preview}</pre>
        </div>
      )}
    </>
  );
}
