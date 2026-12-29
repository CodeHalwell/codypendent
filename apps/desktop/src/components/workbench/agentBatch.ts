import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { EventBody } from "@codypendent/protocol";
import { sanitizeFailureText } from "../../failure.js";
import type { QuestionPromptView } from "../../types.js";
import { describeError } from "../localConfig.js";
import { requirePageKey } from "./pageKey.js";

export interface Task { objective: string; model: string }
export interface Agent {
  id: string;
  task: Task;
  phase: "starting" | "running" | "stopping" | "completed" | "failed" | "cancelled" | "interrupted";
  session: string | null;
  run: string | null;
  activity: string;
  tools: number;
  error: string | null;
  reply: string;
  approvals: (Extract<EventBody, { type: "ApprovalRequested" }> & { revision: number })[];
  questions: { question_id: string; revision: number; questions: QuestionPromptView[] }[];
  patch: {
    artifact: { id: string; byte_length: number };
    files: string[]; additions: number; deletions: number;
    preview: string; preview_truncated: boolean;
  } | null;
}

export const live = ({ phase }: Agent) => phase === "starting" || phase === "running" || phase === "stopping";
export const failure = (error: unknown) => sanitizeFailureText(describeError(error));

type Command = "agents_list" | "agents_start" | "agents_approve" | "agents_answer" | "agents_cancel" | "agents_patch";
export async function request<T>(repository: string, command: Command, args?: Record<string, unknown>): Promise<T> {
  return invoke<T>(command, { ...args, repository, pageKey: requirePageKey() });
}

// Runs belong to the native process. Closing the pane only pauses observation.
// A new mount or a return to this repository picks up the current batch.
export function useBatch(repository: string, active: boolean) {
  const [batch, setBatch] = useState<Agent[]>();
  const [error, setError] = useState<string>();
  const [revision, setRevision] = useState(0);
  const refresh = () => setRevision(value => value + 1);
  useEffect(() => {
    if (!active) return;
    let current = true;
    let timer: number | undefined;
    const poll = async () => {
      try {
        const next = await request<Agent[]>(repository, "agents_list");
        if (!current) return;
        setError(undefined);
        setBatch(next);
        if (next.some(live)) timer = window.setTimeout(poll, 750);
      } catch (error) {
        if (current) setError(failure(error));
      }
    };
    if (!window.__CODY_WORKBENCH_PAGE__) window.addEventListener("cody-workbench-ready", poll, { once: true });
    void poll();
    return () => {
      current = false;
      window.clearTimeout(timer);
      window.removeEventListener("cody-workbench-ready", poll);
    };
  }, [active, repository, revision]);

  const launch = async (tasks: Task[]) => {
    const next = await request<Agent[]>(repository, "agents_start", { tasks });
    setBatch(next);
    refresh();
    return next;
  };
  return { batch, error, refresh, launch };
}

export function patchSummary(agents: Agent[]) {
  const files = new Set<string>();
  const overlaps = new Set<string>();
  let additions = 0;
  let deletions = 0;
  for (const { patch } of agents) {
    if (!patch) continue;
    additions += patch.additions;
    deletions += patch.deletions;
    for (const file of new Set(patch.files)) {
      if (files.has(file)) overlaps.add(file);
      files.add(file);
    }
  }
  return { count: files.size, overlaps: [...overlaps], additions, deletions };
}
