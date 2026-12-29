import { Channel, invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState } from "react";
import { Square, Sparkles } from "lucide-react";
import { requirePageKey } from "./pageKey.js";
import type { WorkspaceProps } from "./workspace.js";
import "./developer-tools.css";
import { recordTest, repairPrompt } from "./testEvidence.js";

export interface ToolProps extends WorkspaceProps {
  onOpenFile?: (path: string, line: number) => void;
  onAsk?: (draft: string) => void;
}

export type Runner = "cargo" | "node" | "vitest" | "unittest" | "pytest";
export interface TestFile {
  path: string;
  runner: Runner;
  cases: { name: string; line: number }[];
}
interface Catalog {
  files: TestFile[];
  debug: string[];
  truncated: boolean;
  skipped: number;
}
export interface Frame {
  name: string;
  path: string;
  line: number;
  watches?: { name: string; value: string }[];
  variables: { name: string; value: string }[];
}
export type Command = { kind: "task"; path: string; program: string; args: string[] };
export type CpuProfile = {
  truncated: boolean;
  rows: { path: string; line: number; name: string; own: number; total: number; count: number }[];
};
export type BreakpointFile = { path: string; lines: number[]; conditions?: Record<string, string> };
export type Run =
  | Command
  | { kind: "profile"; path: string; args?: string[] }
  | {
      kind: "debug";
      args?: string[];
      skipEntry?: boolean;
      modules?: BreakpointFile[];
      path: string;
      lines: number[];
      conditions?: Record<string, string>;
      watches?: string[];
    }
  | { kind: "test"; path: string; runner: Runner; name: string; coverage: boolean };
type Action = "continue" | "next" | "into" | "out" | "stop";
type Result =
  | { kind: "output"; text: string }
  | { kind: "profile"; profile: CpuProfile }
  | { kind: "paused"; frames: Frame[] }
  | { kind: "exit"; ok: boolean; code: number | null };
interface Status {
  request?: Run;
  state: "idle" | "running" | "paused" | "stopped" | "passed" | "failed" | "error";
  frames?: Frame[];
  error?: string;
}

export function useCatalog(repository: string, active: boolean) {
  return useResource<Catalog>(repository, active, "discover_tests");
}

export function useResource<T>(repository: string, active: boolean, command: string) {
  const [revision, refresh] = useState(0);
  const [catalog, setCatalog] = useState<T>();
  const [error, fail] = useState("");
  useEffect(() => {
    if (!active) return;
    let current = true;
    const load = async () => {
      fail("");
      setCatalog(undefined);
      try {
        const result = await invoke<T>(command, { repository, pageKey: requirePageKey() });
        if (current) setCatalog(result);
      } catch (error) {
        if (current) fail(String(error));
      }
    };
    if (!window.__CODY_WORKBENCH_PAGE__) window.addEventListener("cody-workbench-ready", load, { once: true });
    void load();
    return () => {
      current = false;
      window.removeEventListener("cody-workbench-ready", load);
    };
  }, [repository, active, revision, command]);
  return { catalog, error, refresh: () => refresh((n) => n + 1) };
}

function update(event: Exclude<Result, { kind: "output" | "profile" }>, request: Run): Status {
  if (event.kind === "paused") return { request, state: "paused", frames: event.frames };
  if (event.code === null) return { request, state: "error", error: "The process exited without a status." };
  return { request, state: event.ok ? "passed" : "failed" };
}

function recordExit(repository: string, request: Run, exit: Extract<Result, { kind: "exit" }>) {
  if (request.kind === "test" && exit.code !== null) recordTest(repository, request, exit.ok);
}

export function useRunner(repository: string) {
  const [status, set] = useState<Status>({ state: "idle" });
  const [profile, showProfile] = useState<CpuProfile>();
  const [log, write] = useState("");
  const job = useRef<string | null>(null);
  useEffect(
    () => () => {
      const id = job.current;
      job.current = null;
      if (id)
        void invoke("dev_control", { id, pageKey: window.__CODY_WORKBENCH_PAGE__, action: "stop" }).catch(() => {});
    },
    [repository],
  );
  async function start(request: Run) {
    if (job.current) return;
    const id = crypto.randomUUID();
    job.current = id;
    write("");
    showProfile(undefined);
    set({ request, state: "running" });
    try {
      const events = new Channel<Result>();
      events.onmessage = (event) => {
        if (job.current !== id) return;
        if (event.kind === "output") write((previous) => (previous + event.text).slice(-65000));
        else if (event.kind === "profile") showProfile(event.profile);
        else {
          set(update(event, request));
          if (event.kind === "exit") {
            job.current = null;
            recordExit(repository, request, event);
          }
        }
      };
      await invoke("dev_start", { pageKey: requirePageKey(), repository, id, request, events });
    } catch (err) {
      if (job.current !== id) return;
      job.current = null;
      set({ request, state: "error", error: String(err) });
    }
  }
  async function control(action: Action) {
    const id = job.current;
    if (!id) return;
    const previous = status;
    if (action === "stop") {
      job.current = null;
      set({ state: "stopped", request: status.request });
    } else set({ request: status.request, state: "running" });
    try {
      await invoke("dev_control", { pageKey: requirePageKey(), id, action });
    } catch (error) {
      if (action === "stop" && !job.current) job.current = id;
      if (job.current === id) set({ ...previous, error: String(error) });
    }
  }
  return { status, profile, log, start, control, busy: status.state === "running" || status.state === "paused" };
}

type Job = ReturnType<typeof useRunner>;

function LaunchSummary({ request }: { request: Extract<Run, { kind: "debug" | "profile" }> }) {
  return (
    <>
      <p>
        {request.kind === "profile"
          ? "Collect function statistics without pausing at breakpoints."
          : request.skipEntry
            ? "Run to a breakpoint."
            : "Pause on entry."}
      </p>
      {request.kind === "debug" &&
        request.modules?.map((file) => (
          <span key={file.path}>
            Breakpoints in <bdi>{file.path}</bdi> · {file.lines.join(", ")}
          </span>
        ))}
      {!!request.args?.length && (
        <pre className="project-argv">
          <bdi>{JSON.stringify(request.args)}</bdi>
        </pre>
      )}
    </>
  );
}

export function Approve({
  repository,
  request,
  cancel,
  start,
}: {
  repository: string;
  request: Run;
  cancel: () => void;
  start: () => void;
}) {
  const name = { task: "Run command", debug: "Start debugger", profile: "Start profiler", test: "Run test" }[
    request.kind
  ];
  return (
    <section className="dev-approve" role="group" aria-label="Run trusted project code">
      <strong>
        {request.kind === "test"
          ? request.runner
          : request.kind === "task"
            ? "Working directory"
            : request.kind === "debug"
              ? "Debug"
              : "Profile"}{" "}
        · <bdi>{request.path || "."}</bdi>
      </strong>
      {(request.kind === "debug" || request.kind === "profile") && <LaunchSummary request={request} />}
      {request.kind === "task" && (
        <>
          <pre className="project-argv">
            <bdi>
              {[request.program, ...request.args]
                .map((arg) => (/^[\w./@:-]+$/.test(arg) ? arg : JSON.stringify(arg)))
                .join(" ")}
            </bdi>
          </pre>
          <p>Tasks can change files, install packages or affect running services.</p>
        </>
      )}
      {request.kind === "test" && (
        <span>
          {request.name || "Entire file"}
          {request.coverage ? " · with coverage" : ""}
        </span>
      )}
      <p>
        This runs project code as your user in <bdi>{repository}</bdi>. Continue only if you trust this checkout.
      </p>
      <div className="dev-row">
        <button type="button" onClick={cancel}>
          Cancel
        </button>
        <button type="button" className="dev-primary" onClick={start}>
          {name}
        </button>
      </div>
    </section>
  );
}

export function Report({ job, onAsk }: { job: Job; onAsk?: ToolProps["onAsk"] }) {
  const { status, log, control, busy } = job;
  const { request, frames, state } = status;
  const view = useRef<HTMLPreElement>(null);
  useEffect(() => {
    if (view.current) view.current.scrollTop = view.current.scrollHeight;
  }, [log]);
  if (!request) return null;
  const paused = state === "paused";
  const debug = request.kind === "debug";
  const title = (debug || request.kind === "profile") && state === "passed" ? "finished" : state;
  function ask() {
    if (!request || request.kind === "task" || request.kind === "profile") return;
    const path = JSON.stringify(request.path);
    const location = frames?.map((f) => JSON.stringify(f.path) + ":" + f.line).join(" ← ");
    const prompt =
      request.kind === "debug"
        ? "Help debug " +
          path +
          ". The debugger " +
          (location ? "paused at " + location : "reported a failed run") +
          ". Inspect the relevant source and propose the next step."
        : repairPrompt(request);
    onAsk?.(prompt);
  }
  return (
    <section className="dev-result">
      <div className="dev-row">
        <strong role="status" data-state={state}>
          {title}
        </strong>
        <bdi>
          {request.kind === "task"
            ? [request.program, ...request.args].join(" ")
            : request.kind === "test" && request.name
              ? request.name
              : request.path}
        </bdi>
        {busy && (
          <button type="button" onClick={() => void control("stop")}>
            <Square size={12} />
            Stop
          </button>
        )}
        {onAsk && (request.kind === "debug" || request.kind === "test") && (paused || state === "failed") && (
          <button
            type="button"
            onClick={ask}
            title="Draft a request using source locations only. Values and logs stay local."
          >
            <Sparkles size={13} />
            {debug ? "Ask about stack" : "Ask agent to fix"}
          </button>
        )}
      </div>
      {status.error && <p role="alert">{status.error}</p>}
      {log && (
        <pre tabIndex={0} ref={view} aria-label="Run output">
          {log}
        </pre>
      )}
    </section>
  );
}
