import { useEffect, useState } from "react";
import { ChatWindow } from "./ChatWindow.js";
import { Browser } from "./Browser.js";
import { Changes } from "./Changes.js";
import { ProjectSearch } from "./ProjectSearch.js";
import { channel } from "./PanelWindows.js";
import { useMod } from "./preferences.js";
import "./workbench.css";

declare global { interface Window { __CODY_PANEL_ADDRESS__?: string } }
interface Scope { repository: string | null; running: boolean; runId: string | null }

export function Detached({ panel }: { panel: string }) {
  useEffect(() => {
    const theme = () => {
      const mood = localStorage.getItem("codypendent.appearance");
      if (mood === "dark" || mood === "light") document.documentElement.dataset.theme = mood;
      else delete document.documentElement.dataset.theme;
    };
    theme();
    window.addEventListener("storage", theme);
    return () => window.removeEventListener("storage", theme);
  }, []);
  return panel === "chat" ? <ChatWindow/> : <DetachedTool panel={panel}/>;
}

function DetachedTool({ panel }: { panel: string }) {
  const [ready, set] = useState(!!window.__CODY_WORKBENCH_PAGE__);
  const [scope, update] = useState<Scope>();
  const [link, connect] = useState<BroadcastChannel>();
  const { mod } = useMod();
  useEffect(() => {
    const wake = () => set(true);
    window.addEventListener("cody-workbench-ready", wake);
    if (window.__CODY_WORKBENCH_PAGE__) wake();
    const bus = new BroadcastChannel(channel);
    bus.onmessage = ({ data }) => { if (data?.type === "workspace") update(data); };
    bus.postMessage({ type: "ready" });
    connect(bus);
    return () => {
      bus.close();
      window.removeEventListener("cody-workbench-ready", wake);
    };
  }, []);
  if (!scope || !ready) return <p role="status">Connecting to the workspace…</p>;
  const { repository } = scope;
  const onAsk = (text: string) => link?.postMessage({ type: "draft", repository, text });
  const onOpenFile = (path: string, line: number) => link?.postMessage({ type: "open", repository, path, line });
  const props = { repository, active: true, onOpenFile, onAsk };
  return <div className="wb-root" data-accent={mod.accent} style={{height:"100dvh",background:"var(--cody-canvas)"}}>
    <div className="wb-body" key={repository}>
      <header className="wb-top"><strong>{panel === "browser" ? "Browser" : panel === "changes" ? "Changes" : "Project search"}</strong>
        <span>{repository || "No repository"}</span>{panel !== "browser" && <small>Read only</small>}</header>
      {panel === "browser" && <Browser {...props} running={scope.running} runId={scope.runId}
        initialAddress={window.__CODY_PANEL_ADDRESS__} onInspect={url => onAsk("Use browser.inspect with screenshot: true to inspect " + url)}/>}
      {panel === "search" && <ProjectSearch {...props} readOnly/>}
      {panel === "changes" && <Changes {...props} readOnly/>}
    </div>
  </div>;
}
