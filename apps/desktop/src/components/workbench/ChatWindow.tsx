import {contextText,type Clip} from "../ContextShelf.js";
import { useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ArrowUpRight, PictureInPicture2 } from "lucide-react";
import type { TranscriptItem } from "../../types.js";
import { Transcript } from "../Transcript.js";
import { requirePageKey } from "./pageKey.js";
import { cats, useMod } from "./preferences.js";
import "./agent-pane.css";
import "./chat-window.css";

declare global { interface Window { __CODY_CHAT_CHANNEL__?: string } }

interface ChatSource {
  repository: string | null;
  sessionId: string | null;
  title: string;
  transcript: readonly TranscriptItem[];
  running: boolean;
  ask: (text: string) => void;
}
interface Snapshot {
  sessionId: string;
  repository: string | null;
  title: string;
  running: boolean;
  items: TranscriptItem[];
  truncated: boolean;
}

const draftLimit = 12_000;
const label = "Open Chat in separate window";

export function ChatPopOut() {
  const [error, fail] = useState("");
  async function open() {
    fail("");
    try {
      if (!("BroadcastChannel" in window)) throw Error("This version of WebKit cannot connect Chat.");
      await invoke("detach_panel", { pageKey: requirePageKey(), panel: "chat", address: null });
    } catch (reason) { fail(String(reason)); }
  }
  return <>
    <button type="button" className="workspace-icon-button" aria-label={label} title={label} onClick={open}>
      <PictureInPicture2 size={14} />
    </button>
    {error && <span role="alert">{error}</span>}
  </>;
}

// Only these two documents get the random channel name from the shell.
// Never use the shared tools channel, URLs or persistent storage for chat.
function subscribe(listener: () => void) {
  window.addEventListener("cody-chat-ready", listener);
  return () => window.removeEventListener("cody-chat-ready", listener);
}
const getChannel = () => window.__CODY_CHAT_CHANNEL__;

// Project visible text, leaving tool payloads, generated widgets, private
// context, approval actions and artifacts in their owning window.
function preview(item: TranscriptItem): TranscriptItem | null {
  const base = { id: item.id.slice(0, 256), timestamp: item.timestamp.slice(0, 64), runId: item.runId?.slice(0, 128) };
  switch (item.type) {
    case "backstage": case "tool_result": return null;
    case "tool_call":
      return { ...base, type: "tool_call", text: "", status: item.status, toolName: item.toolName?.slice(0, 120) };
    case "approval": case "question":
      return { ...base, type: "system", text: "Review this " + item.type + " in the main window." };
    default:
      return { ...base, type: item.type, text: item.text, tone: item.tone, modelId: item.modelId?.slice(0, 160) };
  }
}

function snapshot({ sessionId, repository, title, running, transcript }: ChatSource): Snapshot | null {
  if (!sessionId) return null;
  const items: TranscriptItem[] = [];
  let remaining = 96_000;
  let index = transcript.length;
  let clipped = false;
  while (index && remaining && items.length < 120 && transcript.length - index < 300) {
    const row = preview(transcript[--index]);
    if (!row) continue;
    if (row.text.length > remaining) {
      row.text = "… " + row.text.slice(-remaining);
      clipped = true;
    }
    remaining -= Math.min(remaining, row.text.length);
    items.push(row);
  }
  return { sessionId, repository, title: title.slice(0, 512), running, items: items.reverse(), truncated: clipped || index > 0 };
}

export function useChatWindow(source: ChatSource) {
  const name = useSyncExternalStore(subscribe, getChannel);
  const current = useRef(source);
  const connection = useRef<BroadcastChannel | null>(null);
  useLayoutEffect(() => { current.current = source; });
  useLayoutEffect(() => {
    if (!name || !("BroadcastChannel" in window)) return;
    const bus = new BroadcastChannel(name);
    connection.current = bus;
    const send = () => bus.postMessage({ type: "snapshot", value: snapshot(current.current) });
    const clear = () => bus.postMessage({ type: "snapshot", value: null });
    bus.onmessage = ({ data }) => {
      if (data?.type === "ready") return send();
      if (data?.type !== "draft" || !Number.isSafeInteger(data.id)) return;
      const { sessionId, repository, ask } = current.current;
      const accepted = !!sessionId && sessionId === data.sessionId && repository === data.repository
        && typeof data.text === "string" && data.text.length <= draftLimit && !!data.text.trim();
      if (accepted) ask(data.text);
      bus.postMessage({ type: "receipt", id: data.id, accepted });
    };
    send();
    window.addEventListener("pagehide", clear);
    return () => {
      window.removeEventListener("pagehide", clear);
      clear();
      bus.close();
      connection.current = null;
    };
  }, [name]);
  // Session changes invalidate the old view immediately. Coalesce token
  // updates so a long streamed response doesn't clone its history per token.
  const { repository, sessionId, running, title, transcript } = source;
  useLayoutEffect(() => {
    connection.current?.postMessage({ type: "snapshot", value: snapshot(current.current) });
  }, [repository, sessionId, running, title]);
  const scheduled = useRef<number | undefined>(undefined);
  useEffect(() => {
    if (!connection.current || scheduled.current !== undefined) return;
    scheduled.current = window.setTimeout(() => {
      scheduled.current = undefined;
      connection.current?.postMessage({ type: "snapshot", value: snapshot(current.current) });
    }, 80);
  }, [transcript]);
  useEffect(() => () => { window.clearTimeout(scheduled.current); scheduled.current = undefined; }, []);
}

function savedMark() {
  try {
    const icon = localStorage.getItem("codypendent.appIcon");
    if (icon === "fold" || cats.some(cat => cat === icon)) return icon;
  } catch { /* Storage unavailable. */ }
  return "midnight";
}

interface Draft { text: string; notice?: string; pending?: number }

export function ChatWindow() {
  const { mod } = useMod();
  const [mark, setMark] = useState(savedMark);
  useEffect(() => {
    const update = () => setMark(savedMark());
    window.addEventListener("storage", update);
    return () => window.removeEventListener("storage", update);
  }, []);
  const name = useSyncExternalStore(subscribe, getChannel);
  const [chat, setChat] = useState<Snapshot | null>(null);
  const [drafts, setDrafts] = useState<Record<string, Draft>>({});
  const link = useRef<BroadcastChannel | null>(null);
  const serial = useRef(0);
  useLayoutEffect(() => {
    setChat(null);
    if (!name || !("BroadcastChannel" in window)) return;
    const bus = new BroadcastChannel(name);
    link.current = bus;
    bus.onmessage = ({ data }) => {
      if (data?.type === "snapshot") setChat(data.value);
      if (data?.type === "receipt") {
        setDrafts(previous => {
          const key = Object.keys(previous).find(id => previous[id].pending === data.id);
          if (!key) return previous;
          const draft = data.accepted ? { text: "", notice: "Added to the main draft. Review and send there." }
            : { text: previous[key].text, notice: "Chat changed. Your text is still here." };
          return { ...previous, [key]: draft };
        });
      }
    };
    bus.postMessage({ type: "ready" });
    return () => { bus.close(); link.current = null; };
  }, [name]);

  // Drafts stay in this window's memory, separately for every checkout and
  // session. A late acknowledgement clears only the draft it accepted.
  const key = JSON.stringify([chat?.repository, chat?.sessionId]);
  const draft = drafts[key] ?? { text: "" };
  function update(value: Draft) {
    setDrafts(previous => ({ ...previous, [key]: value }));
  }
  useEffect(()=>{
    function quote(e:Event){
      const clip=(e as CustomEvent<Clip>).detail;
      if(!chat||draft.pending)return;
      const text=draft.text+contextText([clip]);
      if(text.length>draftLimit)update({...draft,notice:"Select a shorter excerpt to quote."});
      else update({text});
    }
    window.addEventListener("cody-attach",quote);
    return ()=>window.removeEventListener("cody-attach",quote);
  },[key,draft,chat]);
  const enabled = !!chat && !draft.pending && !!draft.text.trim() && draft.text.length <= draftLimit;
  function relay() {
    if (!chat || !link.current || !enabled) return;
    const id = ++serial.current;
    update({ text: draft.text, pending: id });
    link.current.postMessage({ type: "draft", id, text: draft.text, repository: chat.repository, sessionId: chat.sessionId });
    window.setTimeout(() => {
      setDrafts(previous => previous[key]?.pending !== id ? previous : { ...previous,
        [key]: { text: previous[key].text, notice: "No confirmation. Check the main draft before trying again." } });
    }, 5000);
  }

  return <div className="wb-root chat-surface chat-window" data-cat={cats.some(cat => cat === mod.accent)}
    data-accent={mod.accent} data-compact={mod.compact} data-mono={mod.mono}>
    <main className="workspace-main">
      <header className="chat-window-heading">
        <img alt="" width={32} height={32} src={"/icons/" + mark + ".png"}/>
        <div><strong>{chat?.title || "Chat"}</strong><small>{chat?.repository || "Codypendent"}</small></div>
        {chat?.running && <span role="status">Running</span>}
      </header>
      {chat?.truncated && <small className="chat-window-notice">Recent messages only. Open the main window for full history.</small>}
      {chat?.items.length ? <Transcript key={key} items={chat.items} connectionStatus="connected" />
        : <p className="chat-window-empty" role="status">{chat ? "Your conversation will appear here."
          : "Open a chat in the main window to see its messages here."}</p>}
      <form className="chat-window-compose" onSubmit={event => { event.preventDefault(); relay(); }}>
        <textarea aria-label="Draft for main chat" placeholder="Write a draft…" rows={3} maxLength={draftLimit}
          key={key} disabled={!chat || !!draft.pending} value={draft.text} onChange={event => update({ text: event.target.value })}/>
        <div>
          <small role="status">{draft.notice || "Review and send in the main window."}</small>
          <button type="submit" disabled={!enabled}>Add to main draft <ArrowUpRight size={16}/></button>
        </div>
      </form>
    </main>
  </div>;
}
