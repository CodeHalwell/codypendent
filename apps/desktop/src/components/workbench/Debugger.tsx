import { useEffect, useRef, useState } from "react";
import { BreakpointFiles, useBreakpoints } from "./Breakpoints.js";
import { LaunchControls, Hotspots, useLaunch } from "./DebugLaunch.js";
import { Activity, Play, StepForward, ArrowDownToLine, ArrowUpFromLine, Circle } from "lucide-react";
import { Approve, Report, useRunner, useCatalog, type Frame, type Run, type ToolProps } from "./developerTools.js";
import { Message, Refresh, useWorkspace, type Preview } from "./workspace.js";

function Stack({
  frames,
  show,
  index,
  open,
}: {
  frames: Frame[];
  show: (index: number) => void;
  index: number;
  open?: ToolProps["onOpenFile"];
}) {
  const current = frames[index] ?? frames[0];
  return (
    <div className="dev-stack">
      <div>
        <h3>Call stack</h3>
        {frames.map((frame, i) => (
          <button key={i} type="button" aria-pressed={current === frame} onClick={() => show(i)}>
            {frame.name}
            <bdi>
              {frame.path}:{frame.line}
            </bdi>
          </button>
        ))}
        {open && (
          <button type="button" onClick={() => open(current.path, current.line)}>
            Open in editor
          </button>
        )}
      </div>
      <div>
        {!!current.watches?.length && (
          <>
            <h3>Watches</h3>
            {current.watches.map((v) => (
              <div className="dev-value" key={v.name}>
                <bdi>{v.name}</bdi>
                <code>{v.value}</code>
              </div>
            ))}
          </>
        )}
        <h3>Variables</h3>
        {current.variables.length === 0 && <span>No local variables</span>}
        {current.variables.map((v, i) => (
          <div className="dev-value" key={i}>
            <bdi>{v.name}</bdi>
            <code>{v.value}</code>
          </div>
        ))}
      </div>
    </div>
  );
}

function Listing({
  path,
  repository,
  points,
  toggle,
  frame,
  busy,
}: {
  path: string;
  repository: string;
  points: number[];
  toggle: (line: number) => void;
  frame?: Frame;
  busy: boolean;
}) {
  const current = useRef<HTMLDivElement>(null);
  const location = frame?.path ?? path;
  const preview = useWorkspace<Preview>(
    { active: !!location, revision: 0, repository },
    "workspace_read_file",
    location,
  );
  const [limit, expand] = useState(300);
  const source = preview.data?.text.split(/\r?\n/) ?? [];
  const count = Math.max(limit, frame?.line ?? 0);
  useEffect(() => {
    current.current?.scrollIntoView?.({ block: "center" });
  }, [frame, preview.data]);
  if (preview.error) return <Message error>{preview.error}</Message>;
  if (!preview.data) return <Message>Reading source…</Message>;
  return (
    <div className="dev-source" aria-label="Breakpoint editor">
      {source.slice(0, count).map((line, i) => {
        const n = i + 1;
        const here = n === frame?.line;
        const marked = location === path && points.includes(n);
        return (
          <div key={i} ref={here ? current : undefined} data-current={here}>
            <button
              type="button"
              disabled={busy}
              aria-label={"Breakpoint at line " + n}
              aria-pressed={marked}
              title={busy ? "Stop debugging to change breakpoints" : "Toggle breakpoint"}
              onClick={() => toggle(n)}
            >
              <Circle size={10} fill={marked ? "currentColor" : "none"} />
              {n}
            </button>
            <code>{line}</code>
          </div>
        );
      })}
      {source.length > count && (
        <button type="button" onClick={() => expand(count + 300)}>
          Show more lines
        </button>
      )}
      {preview.data.truncated && <Message error>Debug entry files must be smaller than 512 KiB.</Message>}
    </div>
  );
}

function debugRequest(
  model: ReturnType<typeof useBreakpoints>,
  watches: string[],
  launch: ReturnType<typeof useLaunch>,
): Run {
  return {
    kind: "debug",
    ...model.request,
    ...launch.args,
    ...(launch.settings.skipEntry ? { skipEntry: true } : {}),
    ...(watches.length ? { watches } : {}),
  };
}

function ProfileResults({ job, open }: { job: ReturnType<typeof useRunner>; open: ToolProps["onOpenFile"] }) {
  const { request, state } = job.status;
  if (request?.kind !== "profile" || job.busy || state === "stopped") return null;
  return <Hotspots profile={job.profile} entry={request.path} open={open} />;
}

function DebugSession({ repository, active, onAsk, onOpenFile }: ToolProps & { repository: string }) {
  const { catalog, error, refresh } = useCatalog(repository, active);
  const [path, change] = useState("");
  const model = useBreakpoints(path);
  const [pending, confirm] = useState<Run>();
  const launch = useLaunch(path);
  const [index, select] = useState(0);
  const job = useRunner(repository);
  const frames = job.status.frames;
  const locked = job.busy || !!pending;
  const {
    edit,
    toggle,
    current: { lines: points, conditions },
  } = model;
  const source = frames?.[index]?.path ?? model.path;
  const [watch, typeWatch] = useState("");
  const [watches, setWatches] = useState<string[]>([]);
  const request = debugRequest(model, watches, launch);
  const cannotLaunch = !path.trim() || !!launch.error;
  return (
    <div className="dev-tools">
      <div className="dev-row">
        <input
          list="debug-files"
          placeholder="Entry file, e.g. src/main.py"
          aria-label="Debug entry file"
          value={path}
          disabled={locked}
          onChange={(e) => change(e.target.value)}
        />
        <datalist id="debug-files">
          {catalog?.debug.map((p) => (
            <option key={p} value={p} />
          ))}
        </datalist>
        <Refresh label="Refresh source files" onClick={refresh} />
        {!locked && (
          <>
            <button
              type="button"
              className="dev-primary"
              disabled={cannotLaunch || !!model.error}
              onClick={() => confirm(request)}
            >
              <Play size={13} />
              Debug
            </button>
            <button
              type="button"
              disabled={cannotLaunch}
              onClick={() => confirm({ kind: "profile", path, ...launch.args })}
            >
              <Activity size={13} /> Profile
            </button>
          </>
        )}
      </div>
      {error && <Message error>{error}</Message>}
      {!locked && !!path && <LaunchControls launch={launch} />}
      {!locked && (
        <p>Choose a Python or Node.js entry file. Click a line number to set a breakpoint before starting.</p>
      )}
      {!locked && !!path && (
        <div>
          <BreakpointFiles key={path} model={model} />
          {points.map((n) => (
            <label key={n} className="dev-row">
              Line {n}{" "}
              <input
                value={conditions[n] ?? ""}
                aria-label={"Condition at line " + n}
                maxLength={128}
                placeholder="Always pause, or enter i >= 3"
                onChange={(e) => edit({ ...conditions, [n]: e.target.value })}
              />
            </label>
          ))}
          <form
            className="dev-row"
            onSubmit={(event) => {
              event.preventDefault();
              if (watch.trim() && watches.length < 20) {
                setWatches([...new Set([...watches, watch.trim()])]);
                typeWatch("");
              }
            }}
          >
            <input
              value={watch}
              aria-label="Watch expression"
              maxLength={128}
              placeholder="Watch a local, e.g. count + 1"
              onChange={(e) => typeWatch(e.target.value)}
            />
            <button type="submit" disabled={!watch.trim() || watches.length >= 20}>
              Add watch
            </button>
          </form>
          <div className="dev-row">
            {watches.map((expr) => (
              <button
                key={expr}
                type="button"
                aria-label={"Remove watch " + expr}
                onClick={() => setWatches(watches.filter((w) => w !== expr))}
              >
                {expr} ×
              </button>
            ))}
          </div>
          <p>
            Use a local variable alone or with one comparison or arithmetic operation and a JSON literal. Unavailable
            conditions pause execution.
          </p>
        </div>
      )}
      {pending && (
        <Approve
          request={pending}
          repository={repository}
          cancel={() => confirm(undefined)}
          start={() => {
            confirm(undefined);
            select(0);
            void job.start(pending);
          }}
        />
      )}
      {frames && (
        <div className="dev-row">
          {(
            [
              ["continue", "Continue", Play],
              ["next", "Step over", StepForward],
              ["into", "Step into", ArrowDownToLine],
              ["out", "Step out", ArrowUpFromLine],
            ] as const
          ).map(([action, label, Icon]) => (
            <button
              key={action}
              type="button"
              onClick={() => {
                select(0);
                void job.control(action);
              }}
            >
              <Icon size={13} />
              {label}
            </button>
          ))}
        </div>
      )}
      <Report job={job} onAsk={onAsk} />
      <ProfileResults job={job} open={onOpenFile} />
      {frames && <Stack frames={frames} index={index} show={select} open={onOpenFile} />}
      {!!path && (
        <Listing
          key={source}
          path={source}
          repository={repository}
          points={model.read(source).lines}
          toggle={toggle}
          frame={frames?.[index]}
          busy={locked}
        />
      )}
    </div>
  );
}

export function Debugger(props: ToolProps) {
  return props.repository ? (
    <DebugSession key={props.repository} {...props} repository={props.repository} />
  ) : (
    <Message>Open a repository to debug project code.</Message>
  );
}
