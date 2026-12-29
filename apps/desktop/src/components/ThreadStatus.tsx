import { createContext, useEffect, useMemo, useState } from "react";
import type { DaemonState } from "../daemonState.js";
import type { SessionSummary } from "../types.js";

export const groups = ["Needs attention", "Working", "Completed", "Snoozed", "Archived", "Other"] as const;
type Group = (typeof groups)[number];
type Mark = { stamp: string; until?: number; group?: Group; folder?: string };
const storageKey = "cody.thread-marks.v1";
function load(): Record<string, Mark> {
  try {
    return JSON.parse(localStorage.getItem(storageKey) ?? "{}") ?? {};
  } catch {
    return {};
  }
}
export function classify(session: SessionSummary, mark?: Mark, live?: Group, now = Date.now()): Group {
  if (live === "Needs attention" || live === "Working") return live;
  if (session.state.toLowerCase() === "archived") return "Archived";
  if (mark?.stamp === session.updated_at) {
    if ((mark.until ?? 0) > now) return "Snoozed";
    if (mark.group) return mark.group;
  }
  return live ?? "Other";
}
export const ThreadStatus = createContext<{
  group: (s: SessionSummary) => Group;
  marks: Record<string, Mark>;
  update: (s: SessionSummary, mark: Partial<Mark>) => void;
}>({ group: () => "Other", marks: {}, update: () => {} });
export function useThreadStatus(state: DaemonState) {
  const [marks, set] = useState(load);
  const [now, tick] = useState(Date.now);
  useEffect(() => {
    const timer = setInterval(() => tick(Date.now()), 30000);
    return () => clearInterval(timer);
  }, []);
  useEffect(() => {
    try {
      localStorage.setItem(storageKey, JSON.stringify(marks));
    } catch {
      /* session only */
    }
  }, [marks]);
  const current = state.sessions.find((x) => x.id === state.activeSessionId);
  const terminal = useMemo(() => {
    if (!state.sessionAttachmentConfirmed || state.isRunning || !current) return;
    let index = state.durableEvents.length - 1;
    while (index >= 0 && !["RunStarted", "RunCompleted"].includes(state.durableEvents[index].body.type))
      index--;
    const last = state.durableEvents[index];
    if (last?.body.type !== "RunCompleted") return;
    const outcome = (last.body as { disposition?: { type?: string } }).disposition?.type;
    return outcome === "Completed" ? "Completed" : outcome === "Failed" ? "Needs attention" : undefined;
  }, [state.durableEvents, state.sessionAttachmentConfirmed, state.isRunning, current]);
  useEffect(() => {
    if (current && terminal)
      set((old) => {
        const mark = old[current.id];
        if (mark?.stamp === current.updated_at && mark.group === terminal) return old;
        return {
          ...old,
          [current.id]: {
            ...mark,
            group: terminal,
            stamp: current.updated_at,
            until: mark?.stamp === current.updated_at ? mark.until : undefined,
          },
        };
      });
  }, [current, terminal]);
  const pending = new Set(
    state.inbox
      .filter(
        (e) =>
          e.state?.type === "Unread" && (e.deep_link.type === "Question" || e.deep_link.type === "Approval"),
      )
      .map((e) => e.source.session_id),
  );
  return {
    marks,
    group: (s: SessionSummary): Group => {
      const active = s.id === state.activeSessionId && state.sessionAttachmentConfirmed;
      const live =
        (active && state.activity.kind === "waiting") || pending.has(s.id)
          ? "Needs attention"
          : active && state.isRunning
            ? "Working"
            : active
              ? terminal
              : undefined;
      return classify(s, marks[s.id], live, now);
    },
    update: (s: SessionSummary, mark: Partial<Mark>) =>
      set((all) => ({
        ...all,
        [s.id]: {
          folder: all[s.id]?.folder,
          ...(all[s.id]?.stamp === s.updated_at ? all[s.id] : {}),
          stamp: s.updated_at,
          ...mark,
        },
      })),
  };
}
