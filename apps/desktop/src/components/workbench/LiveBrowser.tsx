import { useEffect, useLayoutEffect, useRef, useState, type MouseEvent, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Camera, Hand, Play, Square, X } from "lucide-react";
import { requirePageKey } from "./pageKey.js";
import "./liveBrowser.css";

interface Frame {
  id: string;
  url: string;
  image?: string;
  width: number;
  height: number;
  control: "agent" | "human";
  stage: string;
  step: number;
  total: number;
  dom?: string;
  console?: string[];
  network?: string[];
}

type Command = { action: "watch" | "take" | "resume" | "stop" }
  | { action: "key"; key: string }
  | { action: "click" | "scroll"; x: number; y: number; delta?: number };

function useLiveSession(sessionId: string | null, active: boolean) {
  const [frame, setFrame] = useState<Frame>();
  const [ended, setEnded] = useState(false);
  const [error, setError] = useState("");
  const queue = useRef(Promise.resolve());
  const generation = useRef(0);
  const misses = useRef(0);

  function receive(next: Frame | null) {
    misses.current = 0;
    setError("");
    if (next) setFrame(old => old?.id === next.id ? { ...old, ...next } : next);
    setEnded(!next);
  }

  async function perform(current: number, command: Command, id?: string) {
    if (generation.current !== current || !active || !sessionId) return;
    try {
      const next = await invoke<Frame | null>("browser_live", {
        pageKey: requirePageKey(), sessionId, id: id ?? null, command,
      });
      if (generation.current === current) receive(next);
    } catch (reason) {
      if (generation.current !== current) return;
      if (command.action === "watch" && ++misses.current < 3) return;
      setError(String(reason));
    }
  }

  function request(command: Command, id?: string) {
    const current = generation.current;
    // Preserve key order and never issue overlapping frame captures.
    queue.current = queue.current.then(() => perform(current, command, id));
    return queue.current;
  }

  useEffect(() => {
    if (!active || !sessionId) return;
    let timer = 0;
    const current = generation.current;
    async function poll() {
      if (window.__CODY_WORKBENCH_PAGE__) await request({ action: "watch" });
      if (generation.current === current) timer = window.setTimeout(poll, 300);
    }
    void poll();
    return () => {
      generation.current++;
      window.clearTimeout(timer);
    };
  }, [active, sessionId]);

  return { frame, ended, error, send: (cmd: Command) => request(cmd, frame?.id) };
}

const tabs = ["Page", "DOM", "Console", "Network"] as const;
type Tab = typeof tabs[number];

function Page({ frame, human, send }: {
  frame: Frame; human: boolean; send: (cmd: Command) => void;
}) {
  function position(event: MouseEvent<HTMLImageElement>) {
    const box = event.currentTarget.getBoundingClientRect();
    return {
      x: Math.min(frame.width - 1, Math.max(0, Math.floor((event.clientX - box.left) * frame.width / box.width))),
      y: Math.min(frame.height - 1, Math.max(0, Math.floor((event.clientY - box.top) * frame.height / box.height))),
    };
  }

  return <div className="wb-live-page">
    {frame.image ? <img src={"data:image/jpeg;base64," + frame.image} alt="Browser session"
      tabIndex={human ? 0 : -1} draggable={false} data-interactive={human}
      onClick={event => {
        if (!human) return;
        event.currentTarget.focus();
        send({ action: "click", ...position(event) });
      }}
      onWheel={event => {
        if (human) send({ action: "scroll", ...position(event), delta: Math.max(-800, Math.min(800, Math.round(event.deltaY))) });
      }}
      onKeyDown={event => {
        if (!human || event.ctrlKey || event.metaKey || event.altKey || event.key === "Tab") return;
        if (Array.from(event.key).length !== 1 && !/^(Enter|Backspace|Delete|Escape|Arrow(Up|Down|Left|Right))$/.test(event.key)) return;
        event.preventDefault();
        event.stopPropagation();
        send({ action: "key", key: event.key });
      }} /> : <span role="status">Waiting for the first frame…</span>}
  </div>;
}

function Log({ tab, frame }: { tab: Exclude<Tab, "Page">; frame: Frame }) {
  if (tab === "DOM") return <pre className="wb-live-log">{frame.dom || "No document yet."}</pre>;
  const rows = (tab === "Console" ? frame.console : frame.network) ?? [];
  return <div className="wb-live-log" aria-label={tab + " log"}>
    {!rows.length ? (tab === "Console" ? "No console messages." : "No requests recorded.") :
      rows.map((line, index) => <div key={index} data-error={/^(error|failed|[45]\d\d) /.test(line)}>{line}</div>)}
  </div>;
}

type Session = { sessionId: string | null; active: boolean };

export function LiveBrowser({ children, ...session }: Session & { children: ReactNode }) {
  const [watching, setWatching] = useState(false);
  return <div className="wb-browser-surface">
    <Inspection key={session.sessionId} {...session} onVisibility={setWatching} />
    <div hidden={watching} className="wb-manual-preview">{children}</div>
  </div>;
}

function Inspection({ sessionId, active, onVisibility }: Session & { onVisibility: (visible: boolean) => void }) {
  const { frame, ended, error, send } = useLiveSession(sessionId, active);
  const [dismissed, setDismissed] = useState<string>();
  const show = frame && frame.id !== dismissed && (!ended || !!frame.image);
  useLayoutEffect(() => onVisibility(!!show), [show, onVisibility]);
  if (!show) return error && active
    ? <div role="status" className="wb-live-notice">Agent browser unavailable. {error}</div>
    : null;
  return <Viewer key={frame.id} frame={frame} ended={ended} error={error} send={send} dismiss={() => setDismissed(frame.id)} />;
}

function progress(frame: Frame, ended: boolean) {
  if (ended) return "Inspection ended";
  if (frame.control === "human") return "Click the page to type or scroll. Keep secrets out of this shared session.";
  return (frame.step ? frame.step + " / " + frame.total + " · " : "") + frame.stage;
}

function Viewer({ frame, ended, send, error, dismiss }: {
  frame: Frame; ended: boolean; send: (cmd: Command) => void; error: string; dismiss: () => void;
}) {
  const [tab, setTab] = useState<Tab>("Page");
  const human = frame.control === "human" && !ended;
  return <section className="wb-preview wb-live" aria-label="Agent browser">
    <header className="wb-live-bar">
      <span className="wb-live-status" data-ended={ended}>
        {ended ? "Last frame" : human ? "Your turn" : "Live"}
      </span>
      <span className="wb-live-url" title={frame.url}>{frame.url}</span>
      {frame.image && <a href={"data:image/jpeg;base64," + frame.image} download="browser.jpg"
        title="Save screenshot" aria-label="Save screenshot"><Camera size={15} /></a>}
      {ended ? <button aria-label="Back to preview" onClick={dismiss}><X size={16} /></button>
        : <>
          <button className="wb-takeover" onClick={() => {
            setTab("Page");
            void send({ action: human ? "resume" : "take" });
          }}>{human ? <><Play size={13} />Resume agent</> : <><Hand size={13} />Take over</>}</button>
          <button title="Stop inspection" aria-label="Stop inspection" onClick={() => void send({ action: "stop" })}>
            <Square size={13} />
          </button>
        </>}
    </header>
    {error && <div role="alert">{error}</div>}
    <nav className="wb-live-tabs" aria-label="Browser tools">
      {tabs.map(name => <button key={name} aria-pressed={tab === name} onClick={() => setTab(name)}>{name}</button>)}
    </nav>
    {tab === "Page" ? <Page frame={frame} human={human} send={send} /> : <Log frame={frame} tab={tab} />}
    <footer className="wb-preview-footer"><span title={frame.stage}>
      {progress(frame, ended)}
    </span></footer>
  </section>;
}
