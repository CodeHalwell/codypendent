import { TerminalHistory } from "./TerminalHistory.js";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { Channel, invoke } from "@tauri-apps/api/core";
import type { ITheme, Terminal as XTerm } from "@xterm/xterm";
import { schedulePaint } from "../../schedulePaint.js";
import { watchTerminalFrames } from "./terminalFrames.js";
import { requirePageKey } from "./pageKey.js";
import { PersistentShells, ShellDeck } from "./ShellDeck.js";
import { bindTuiSelection } from "./tuiSelection.js";
import { TuiClipboard } from "./TuiClipboard.js";
import { TuiHandoff } from "./TuiHandoff.js";
import "@xterm/xterm/css/xterm.css";
import { shareTerminal, type TerminalPrompt } from "./sharedTerminal.js";
import { joinMark } from "./terminalPixels.js";
import "./terminal.css";

export type DevContainer = {kind:"devcontainer"; target:string; readOnly?:boolean; ports?:number[]};
export type Remote = DevContainer | {kind:"docker"; target:string} | {kind:"ssh"; target:string; port?:number};

interface TerminalProps {
  shellId?:number;
  remote?: Remote;
  repository: string | null;
  active: boolean;
  sessionId?: string | null;
  onOpenSession?: (id:string)=>void;
  persist?: boolean;
  program?: "shell" | "tui";
}

function tuiTheme() {
  const theme = document.documentElement.dataset.theme;
  if (theme === "light" || theme === "dark") return theme;
  return window.matchMedia("(prefers-color-scheme: light)").matches ? "light" : "dark";
}

function configureTui(term: XTerm) {
  term.textarea?.setAttribute("aria-label", "Codypendent TUI input");
  term.attachCustomKeyEventHandler(event => {
    if (event.isComposing || event.key !== "Enter" || !event.shiftKey || event.altKey || event.ctrlKey || event.metaKey) return true;
    // xterm normally sends Enter for both. Crossterm recognises Shift+Enter via CSI u.
    event.preventDefault();
    if (event.type === "keydown") term.input("\x1b[13;2u", true);
    return false;
  });
}

function colors(host: HTMLElement): ITheme {
  // xterm draws on a canvas and cannot interpret CSS token functions such as light-dark().
  const probe = document.createElement("span");
  host.append(probe);
  const color = (token: string) => {
    probe.style.color = token === "panel" ? "var(--ide-editor, var(--cody-panel))" : "var(--cody-" + token + ")";
    return getComputedStyle(probe).color;
  };
  const theme = {
    background: color("panel"), foreground: color("text"),
    cursor: color("accent"), cursorAccent: color("panel"),
    selectionBackground: color("border-strong"),
    red: color("danger-soft"), green: color("success"), yellow: color("warning-text"),
    blue: color("link"), magenta: color("purple-text"), cyan: color("teal"),
    brightBlack: color("text-faint"), brightWhite: color("text"),
  };
  probe.remove();
  return theme;
}

function observePane(host: HTMLElement, term: XTerm, fit: () => void) {
  const stopWatching = watchTerminalFrames(term);
  let cancel: (() => void) | undefined;
  const resize = () => {
    cancel ??= schedulePaint(() => {
      cancel = undefined;
      if (host.clientWidth && host.clientHeight) fit();
    });
  };
  // The PTY remains live while the window is covered. Refresh from xterm's
  // parsed buffer, including when the dimensions didn't change. Never
  // re-open the PTY, replay bytes or move focus away from another editor.
  const restore = () => {
    if (document.hidden || !host.clientWidth || !host.clientHeight) return;
    cancel?.();
    cancel = undefined;
    fit();
    term.refresh(0, term.rows - 1);
  };
  window.addEventListener("focus", restore);
  window.addEventListener("pageshow", restore);
  document.addEventListener("visibilitychange", restore);
  const update = () => { term.options.theme = colors(host); };
  const observer = new ResizeObserver(resize);
  observer.observe(host);
  const theme = new MutationObserver(update);
  theme.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme"] });
  const workbench = host.closest(".wb-root");
  if (workbench) theme.observe(workbench, { attributes: true, attributeFilter: ["data-accent", "style"] });
  const preference = window.matchMedia("(prefers-color-scheme: light)");
  preference.addEventListener("change", update);
  return () => {
    stopWatching();
    cancel?.();
    window.removeEventListener("focus", restore);
    window.removeEventListener("pageshow", restore);
    document.removeEventListener("visibilitychange", restore);
    observer.disconnect();
    theme.disconnect();
    preference.removeEventListener("change", update);
  };
}

interface Sharing {
  setReady: (ready: boolean) => void;
  setShared: (shared: boolean) => void;
  setPrompt: (prompt: TerminalPrompt | null) => void;
}

function connect(term: XTerm, repository: string, pageKey: string, report: (message: string) => void, ui: Sharing, tui: boolean, resume?: string, remote?: Remote) {
  let sharing: ReturnType<typeof shareTerminal> | undefined;
  const session = { id: crypto.randomUUID(), pageKey };
  const output = new Channel<ArrayBuffer>();
  let closed = false;
  const close = () => {
    if (closed) return;
    closed = true;
    sharing?.revoke();
    ui.setReady(false);
    ui.setShared(false);
    term.options.disableStdin = true;
    void invoke("terminal_close", session).catch(() => {});
  };
  const fail = (error: unknown) => {
    if (closed) return;
    report(String(error));
    close();
  };
  output.onmessage = (data) => {
    if (closed) return;
    if (data.byteLength === 0) {
      report(tui ? "Codypendent TUI exited." : "Shell exited.");
      close();
      return;
    }
    // xterm keeps its UTF-8 decoder across writes, including split code points.
    sharing?.record(new Uint8Array(data));
    term.write(new Uint8Array(data), () => {
      if (!closed) void invoke("terminal_ack", session).catch(fail);
    });
  };
  const ready = invoke<void>("terminal_open", {
    ...session, repository, cols: term.cols, rows: term.rows, output,
    ...(remote ? { remote } : {}),
    ...(tui ? { program: "tui", theme: tuiTheme(), resume } : {}),
  }).then(() => {
    // Unmount can race a repository check or the native shell startup.
    if (closed) return invoke<void>("terminal_close", session);
    ui.setReady(true);
  }).catch(fail);
  let pending = ready;
  // Keep this per PTY, including keystrokes typed before sharing began. Never
  // send a command followed by Enter into a partially typed user line.
  const input = { pending: false, revision: 0 };
  const send = (bytes: Uint8Array, owner?: ReturnType<typeof shareTerminal>) => {
    const revision = input.revision;
    const result = pending.then(async () => {
      if (owner && (closed || sharing !== owner)) throw new Error("Terminal sharing ended.");
      if (owner && bytes[0] !== 3 && revision !== input.revision) throw new Error("Terminal input changed.");
      for (let i = 0; !closed && i < bytes.length; i += 16384) {
        await invoke("terminal_write", { ...session, data: Array.from(bytes.subarray(i, i + 16384)) })
          .catch(error => { fail(error); throw error; });
      }
    });
    // Revocation rejects the agent request without closing the user's shell.
    pending = result.catch(() => {});
    return result;
  };
  const userInput = (bytes: Uint8Array) => {
    if (bytes.length === 0) return;
    input.revision++;
    const last = bytes[bytes.length - 1];
    input.pending = last !== 13 && last !== 3;
    sharing?.cancelCommand();
    void send(bytes);
  };
  term.onData((text) => userInput(new TextEncoder().encode(text)));
  term.onBinary((bytes) => userInput(Uint8Array.from(bytes, (c) => c.charCodeAt(0))));
  term.onResize(({ cols, rows }) => {
    void ready.then(() => {
      if (!closed) return invoke("terminal_resize", { ...session, cols, rows });
    }).catch(fail);
  });
  const revoke = () => {
    sharing?.revoke();
    sharing = undefined;
    ui.setShared(false);
  };
  return {
    id: session.id,
    close,
    revoke,
    toggle() {
      if (closed || tui) return;
      if (sharing) return revoke();
      sharing = shareTerminal(repository, text => send(new TextEncoder().encode(text), sharing), ui.setPrompt, input, revoke);
      ui.setShared(true);
    },
  };
}

function Pty({ repository, active, sessionId, program, restart, onOpenSession, resume, remote, shellId }: TerminalProps & {
  repository: string; restart: (id?:string) => void; resume?:string;
}) {
  const tui = program === "tui";
  const [emulator, setEmulator] = useState<XTerm>();
  const host = useRef<HTMLDivElement>(null);
  const focus = useRef<(() => void) | null>(null);
  const connection = useRef<ReturnType<typeof connect> | undefined>(undefined);
  const [ready, setReady] = useState(false);
  const [shared, setShared] = useState(false);
  const [prompt, setPrompt] = useState<TerminalPrompt | null>(null);
  const [requested, setRequested] = useState(active);
  const [notice, setNotice] = useState<string | null>(null);
  useLayoutEffect(() => { connection.current?.revoke(); }, [sessionId]);
  useEffect(() => {
    if (active) {
      setRequested(true);
      focus.current?.();
    }
  }, [active]);

  useEffect(() => {
    const element = host.current;
    if (!requested || !element) return;
    let disposed = false;
    let term: XTerm | undefined;
    let disconnect: (() => void) | undefined;
    let unbindSelection: (() => void) | undefined;
    let removeMark: (() => void) | undefined;
    const start = async () => {
      const pageKey = requirePageKey();
      const [{ Terminal }, { FitAddon }] = await Promise.all([import("@xterm/xterm"), import("@xterm/addon-fit")]);
      if (disposed) return;
      const style = getComputedStyle(element);
      const terminal = new Terminal({
        macOptionClickForcesSelection: tui,
        theme: colors(element), fontFamily: style.getPropertyValue("--cody-mono").trim(),
        fontSize: tui ? 14 : 13, lineHeight: 1.2, cursorBlink: true, scrollback: 10000,
      });
      term = terminal;
      const fit = new FitAddon();
      terminal.loadAddon(fit);
      terminal.open(element);
      setEmulator(terminal);
      if (tui) {
        configureTui(terminal);
        unbindSelection = bindTuiSelection(element, terminal);
        removeMark = joinMark(terminal, element);
      }
      focus.current = () => {
        if (element.clientWidth && element.clientHeight) {
          fit.fit();
          terminal.refresh(0, terminal.rows - 1);
          terminal.focus();
        }
      };
      focus.current();
      disconnect = observePane(element, terminal, () => fit.fit());
      connection.current = connect(terminal, repository, pageKey, setNotice, { setReady, setShared, setPrompt }, tui, resume, remote);
    };
    void start().catch((error) => { if (!disposed) setNotice(String(error)); });
    return () => {
      disposed = true;
      focus.current = null;
      connection.current?.close();
      connection.current = undefined;
      unbindSelection?.();
      removeMark?.();
      disconnect?.();
      term?.dispose();
    };
  }, [requested, repository, tui, resume, remote]);

  return (
    <section className="workbench-terminal" data-program={program} aria-label={tui ? "Codypendent TUI" : "Terminal"} hidden={!active}>
      {ready && tui && emulator && <div className="tui-actions">
        <TuiClipboard term={emulator}/>
        <TuiHandoff id={()=>connection.current?.id} sessionId={sessionId} repository={repository}
        onOpenSession={onOpenSession} resume={restart}/>
      </div>}
      {ready && !tui && !remote && <div className="wb-sharing">
        {emulator && <TerminalHistory term={emulator} repository={repository} shellId={shellId}/>}
        <span>{shared ? "Agent can read new output. Confirm each command." : "Private terminal"}</span>
        <button type="button" disabled={sessionId === null} aria-pressed={shared} onClick={() => connection.current?.toggle()}>
          {shared ? "Stop sharing" : "Share with agent"}
        </button>
      </div>}
      {prompt && <div className="wb-terminal-request" role="alert" aria-label="Agent terminal request">
        {prompt.command ? <><strong>Agent wants to run</strong><pre>{prompt.command}</pre></>
          : <strong>Agent wants to interrupt the current process.</strong>}
        <div><button type="button" onClick={() => prompt.decide(false)}>Decline</button>
          <button type="button" onClick={() => prompt.decide(true)}>{prompt.label}</button></div>
      </div>}
      <div className="workbench-terminal-host" ref={host} onKeyDown={(event) => event.stopPropagation()} />
      {notice && <div className="workbench-terminal-notice" role="status">
        <span>{notice}</span><button type="button" onClick={()=>restart()}>{tui ? "Restart TUI" : "Restart terminal"}</button>
      </div>}
    </section>
  );
}

function Restartable(props: TerminalProps & { repository:string }) {
  const [launch, setLaunch] = useState<{attempt:number; resume?:string}>({attempt:0});
  return <Pty key={launch.attempt} {...props} resume={launch.resume}
    restart={resume => setLaunch({attempt:launch.attempt+1,resume})} />;
}

export function Terminal({ repository, active, sessionId, program = "shell", persist, onOpenSession }: TerminalProps) {
  if (!repository) return active ? <p className="workbench-terminal-empty">
    {program === "tui" ? "Select a repository to open the Codypendent TUI." : "Select a repository to open a terminal."}
  </p> : null;
  if (program === "tui") return <Restartable key={repository} repository={repository}
    active={active} sessionId={sessionId} program="tui" onOpenSession={onOpenSession}/>;
  const Deck = persist ? PersistentShells : ShellDeck;
  return <Deck key={repository} repository={repository} active={active}>
    {(visible,id) => <Restartable key={id} shellId={id} repository={repository} active={visible} sessionId={sessionId} program="shell"/>}
  </Deck>;
}


export function RemoteTerminal(props: {remote:Remote; repository:string; active:boolean}) {
  return <Restartable {...props} program="shell" />;
}
