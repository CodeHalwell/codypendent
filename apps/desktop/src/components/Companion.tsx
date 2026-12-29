import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { requirePageKey } from "./workbench/pageKey.js";
import { canReviewApproval } from "../approval.js";
import { runLifecycleAffordance, type DaemonState } from "../daemonState.js";
import type { DesktopTransport } from "../transport.js";
import type { QuestionOutcomeView, TranscriptItem } from "../types.js";
import type { SteerOutcome } from "../useDaemon.js";

type Owner = {
  state: DaemonState;
  repo?: string;
  transport?: DesktopTransport | null;
  busy: boolean;
  send: (s: string) => Promise<boolean | void>;
  steer: (s: string) => Promise<SteerOutcome>;
  approve: (id: string) => Promise<void>;
  reject: (id: string) => Promise<void>;
  answer: (id: string, outcome: QuestionOutcomeView) => Promise<void>;
  cancelRecovery: () => void;
};
type Request = {
  action: string;
  revision: string;
  text?: string;
  id?: string;
  decision?: number;
  answers?: string[][];
};
type Link = { url: string; port: number };
function control<T>(action: string, payload?: unknown) {
  return invoke<T>("companion_control", { pageKey: requirePageKey(), action, payload });
}
export function validAnswers(item: TranscriptItem, answers?: string[][]): answers is string[][] {
  const prompts = item.questionPrompts;
  return (
    !!prompts?.length &&
    Array.isArray(answers) &&
    answers.length === prompts.length &&
    prompts.every((p, i) => {
      const values = answers[i];
      return (
        Array.isArray(values) &&
        values.length > 0 &&
        (p.multiple || values.length === 1) &&
        new Set(values).size === values.length &&
        values.every(
          (v) => typeof v === "string" && v.trim() && (p.custom || p.options.some((o) => o.label === v)),
        )
      );
    })
  );
}
function revision({ state, busy }: Owner, count: number) {
  return JSON.stringify([
    count,
    state.activeSessionId,
    state.activeRunId,
    state.runState,
    state.isRunning ? null : state.lastSequence,
    busy,
  ]);
}
export function snapshot(owner: Owner, count: number, result: string) {
  const { state: s } = owner;
  const recent = s.transcript.slice(-200);
  const patch = recent
    .slice()
    .reverse()
    .find((i) => i.diffPreview);
  return {
    revision: revision(owner, count),
    sequence: s.lastSequence,
    title: s.activeSessionTitle || "Codypendent",
    status: s.runState ?? (s.isRunning ? "Working" : "Ready"),
    running: s.isRunning,
    lifecycle: runLifecycleAffordance(s),
    result,
    messages: recent
      .filter((i) => ["assistant", "user", "failure"].includes(i.type))
      .slice(-6)
      .reverse()
      .map((i) => i.type + " · " + i.text.slice(-8000)),
    decisions: recent
      .filter((i) => i.type === "approval" || (i.type === "question" && i.questionPrompts?.length))
      .map((i) => ({
        id: i.id,
        text: i.text,
        approvalId: i.approvalId,
        approvalAction: i.approvalAction,
        decisionRevision: i.decisionRevision,
        reviewable: canReviewApproval(i.approvalAction),
        questionPrompts: i.questionPrompts,
      })),
    patchId: patch?.id ?? "",
    diff: patch?.diffPreview?.slice(0, 120000),
  };
}
export async function dispatchRemote(owner: Owner, cmd: Request, count: number) {
  const { state: s, transport } = owner;
  if (
    s.status !== "connected" ||
    !s.activeSessionId ||
    !s.sessionAttachmentConfirmed ||
    s.attachingSessionId ||
    owner.busy ||
    cmd.revision !== revision(owner, count)
  )
    throw Error("Stale session");
  if (
    cmd.action === "start" &&
    !s.isRunning &&
    !s.activeRunId &&
    !s.transcript.some((i) => i.approvalId || i.questionId) &&
    typeof cmd.text === "string" &&
    cmd.text.trim()
  ) {
    if ((await owner.send(cmd.text)) === false) throw Error("Run rejected");
    return;
  }
  if (cmd.action === "steer" && s.isRunning && typeof cmd.text === "string" && cmd.text.trim()) {
    if (!(await owner.steer(cmd.text)).accepted) throw Error("Steering rejected");
    return;
  }
  if (
    (cmd.action === "pause" || cmd.action === "resume") &&
    cmd.action === runLifecycleAffordance(s) &&
    s.activeRunId &&
    transport
  ) {
    const fn = cmd.action === "pause" ? transport.pauseRun : transport.resumeRun;
    if (!fn) throw Error("Unavailable");
    owner.cancelRecovery();
    return fn.call(transport, s.activeRunId);
  }
  const item = s.transcript.find((i) => i.id === cmd.id && i.decisionRevision === cmd.decision);
  if (item?.type === "approval" && item.approvalId) {
    if (cmd.action === "approve" && canReviewApproval(item.approvalAction))
      return owner.approve(item.approvalId);
    if (cmd.action === "reject") return owner.reject(item.approvalId);
  }
  if (
    item?.type === "question" &&
    item.questionId &&
    cmd.action === "answer" &&
    validAnswers(item, cmd.answers)
  )
    return owner.answer(item.questionId, { type: "Answered", answers: cmd.answers });
  throw Error("Action unavailable");
}

export function useCompanion(owner: Owner) {
  const live = useRef(owner);
  live.current = owner;
  const enabled = useRef(false);
  const [link, set] = useState<Link>();
  const [error, report] = useState("");
  const [visible, show] = useState(false);
  const [pending, wait] = useState(false);
  const id = owner.state.activeSessionId;
  const active =
    id &&
    owner.state.status === "connected" &&
    owner.state.sessionAttachmentConfirmed &&
    !owner.state.attachingSessionId;
  const generation = useRef(0);
  useEffect(
    () => () => {
      generation.current++;
      set(undefined);
      show(false);
      if (enabled.current && window.__CODY_WORKBENCH_PAGE__) void control("stop").catch(() => {});
      enabled.current = false;
    },
    [id, owner.repo, active],
  );
  useEffect(() => {
    if (!link || !active) return;
    let stopped = false,
      timer: ReturnType<typeof setTimeout>,
      count = 0,
      result = "";
    async function tick() {
      try {
        const cmd = await control<Request | null>("sync", snapshot(live.current, count, result));
        if (stopped) return;
        if (cmd) {
          try {
            await dispatchRemote(live.current, cmd, count);
            result = "Sent to desktop";
          } catch {
            result = "Action unavailable or changed. Check the desktop.";
          }
          count++;
        }
        if (!stopped) timer = setTimeout(() => void tick(), 900);
      } catch {
        if (!stopped) {
          set(undefined);
          report("Pairing ended");
        }
      }
    }
    void tick();
    return () => {
      stopped = true;
      clearTimeout(timer);
    };
  }, [link, active]);
  async function pair() {
    const current = generation.current;
    wait(true);
    report("");
    try {
      const result = await control<Link>("start");
      if (current === generation.current) {
        enabled.current = true;
        set(result);
      } else await control("stop");
    } catch (e) {
      report(String(e));
    } finally {
      wait(false);
    }
  }
  return (
    <>
      <button type="button" onClick={() => show(!visible)}>
        {link ? "● Paired" : "Companion"}
      </button>
      {visible && (
        <div className="context-preview">
          {!link ? (
            <>
              <span>
                Share this chat for one hour. The private link can read messages, start or steer tasks and
                decide approvals.
              </span>
              <button type="button" disabled={!active || pending} onClick={() => void pair()}>
                {active ? "Enable pairing" : "Attach a chat first"}
              </button>
            </>
          ) : (
            <>
              <span>Loopback port {link.port} · forward over SSH on another device</span>
              <button
                type="button"
                onClick={() =>
                  void navigator.clipboard.writeText(link.url).then(
                    () => report("Private link copied"),
                    () => report("Clipboard unavailable"),
                  )
                }
              >
                Copy private link
              </button>
              <button
                type="button"
                onClick={() => {
                  enabled.current = false;
                  set(undefined);
                  void control("stop").catch(() => report("Pairing expired"));
                }}
              >
                Revoke
              </button>
            </>
          )}
          {error}
        </div>
      )}
    </>
  );
}

type Row = {
  agent: string;
  ready: boolean;
  cooldown_until?: number;
  health?: {
    attempts: number;
    completed: number;
    seconds: number;
    context?: [number, number];
    window?: { remaining_percent: number; observed_at: number; reset_at: number };
  };
};
export function SubscriptionPanel() {
  const [rows, set] = useState<Row[]>();
  const [error, report] = useState("");
  useEffect(() => {
    let stale = false;
    async function refresh() {
      try {
        const rows = await invoke<Row[]>("subscription_dashboard", { pageKey: requirePageKey() });
        if (!stale) {
          set(rows);
          report("");
        }
      } catch (e) {
        if (!stale) {
          set(undefined);
          report(String(e));
        }
      }
    }
    void refresh();
    const t = setInterval(() => void refresh(), 30000);
    return () => {
      stale = true;
      clearInterval(t);
    };
  }, []);
  const now = Date.now() / 1000;
  return (
    <div className="context-preview">
      <strong>Subscriptions · last reported</strong>
      {error || (!rows && "Loading…")}
      {rows?.map(({ agent, ready, health: h, cooldown_until }) => {
        const w = h?.window;
        const fresh = w && now >= w.observed_at && now - w.observed_at < 900 && now < w.reset_at;
        return (
          <div key={agent} style={{ width: "100%" }}>
            <b>{agent}</b> · {ready ? "configured" : "setup required"} ·{" "}
            {cooldown_until && cooldown_until > now
              ? "cooldown until " + new Date(cooldown_until * 1000).toLocaleTimeString()
              : fresh
                ? w.remaining_percent + "% left · resets " + new Date(w.reset_at * 1000).toLocaleString()
                : w
                  ? "allowance stale"
                  : "allowance unknown"}
            {!!h?.attempts && (
              <>
                {" "}
                · {h.completed}/{h.attempts} completed · {Math.round(h.seconds / h.attempts)}s avg
              </>
            )}
            {h?.context && <> · context {h.context.join(" / ")}</>}
          </div>
        );
      })}
    </div>
  );
}
