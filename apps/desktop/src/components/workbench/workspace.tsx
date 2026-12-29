import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { RefreshCw } from "lucide-react";
import { requirePageKey } from "./pageKey.js";
import "./workspace.css";

export interface WorkspaceProps {
  repository: string | null;
  active: boolean;
}

export interface RequestContext {
  repository: string;
  active: boolean;
  revision: number;
  live?: boolean;
}

export interface Preview { text: string; truncated: boolean }

interface Resource<T> { key: string; data?: T; error?: string }

export function useWorkspace<T>(
  context: RequestContext,
  command: "workspace_list_files" | "workspace_read_file" | "workspace_changes" | "workspace_diff",
  path?: string,
  staged?: boolean,
): Resource<T> {
  const { repository, active, revision, live } = context;
  const key = JSON.stringify([repository, command, path, staged]);
  const [result, setResult] = useState<Resource<T>>();
  useEffect(() => {
    if (!active) return;
    let current = true;
    let loading = false;
    let queued = false;
    let timer: number | undefined;

    // A terminal or another process can edit a file without changing its Git
    // status. Watch the list and open diffs independently of editor saves.
    function schedule(delay: number) {
      window.clearTimeout(timer);
      if (current && live && !document.hidden) timer = window.setTimeout(load, delay);
    }
    function resume() {
      if (loading) queued = true;
      schedule(100);
    }
    async function load() {
      if (!current || loading || (live && document.hidden)) return;
      loading = true;
      queued = false;
      try {
        const pageKey = requirePageKey();
        const data = await invoke<T>(command, { pageKey, repository, path, staged });
        if (current && !queued) setResult({ key, data });
      } catch (error) {
        if (current && !queued) setResult({ key, error: error instanceof Error ? error.message : String(error) });
      } finally {
        loading = false;
        if (live) schedule(queued ? 100 : 2500);
      }
    }
    if (!window.__CODY_WORKBENCH_PAGE__) {
      window.addEventListener("cody-workbench-ready", load, { once: true });
    }
    if (live) {
      window.addEventListener("focus", resume);
      window.addEventListener("pageshow", resume);
      document.addEventListener("visibilitychange", resume);
    }
    void load();
    return () => {
      current = false;
      window.clearTimeout(timer);
      window.removeEventListener("cody-workbench-ready", load);
      window.removeEventListener("focus", resume);
      window.removeEventListener("pageshow", resume);
      document.removeEventListener("visibilitychange", resume);
    };
  }, [active, revision, repository, path, staged, command, key, live]);
  return result?.key === key ? result : { key };
}

export function Message({ children, error }: { children: ReactNode; error?: boolean }) {
  return <p className="wb-message" role={error ? "alert" : "status"}>{children}</p>;
}

export function Refresh({ label, onClick }: { label: string; onClick: () => void }) {
  return <button className="wb-icon" type="button" aria-label={label} title={label} onClick={onClick}>
    <RefreshCw size={14} aria-hidden />
  </button>;
}

export function Name({ path }: { path: string }) {
  const slash = path.lastIndexOf("/");
  return <span className="wb-path" title={path}>
    <bdi>{path.slice(slash + 1)}</bdi>
    {slash > 0 && <bdi className="wb-parent">{path.slice(0, slash)}</bdi>}
  </span>;
}

export function Source({ preview, added = false, line }: { preview: Preview; added?: boolean; line?: number }) {
  const target = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    target.current?.scrollIntoView?.({ block: "center" });
  }, [line, preview]);
  const [count, setLimit] = useState(500);
  const limit = Math.max(count, Math.min((line ?? 0) + 1, 10000));
  const lines = preview.text.split(/\r?\n/);
  if (lines.at(-1) === "") lines.pop();
  if (!lines.length) return <Message>Empty file</Message>;
  return <>
    <div className="wb-code">
      {lines.slice(0, limit).map((text, index) =>
        <div ref={index === line ? target : undefined} data-target={index === line || undefined} className={added ? "wb-line addition" : "wb-line"} key={index}>
          <span className="wb-number">{index + 1}</span>
          {added && <span className="wb-sign">+</span>}
          <code>{text}</code>
        </div>
      )}
    </div>
    {lines.length > limit
      ? <button type="button" className="wb-more" onClick={() => setLimit(limit + 500)}>Show next {Math.min(lines.length - limit, 500)} lines</button>
      : preview.truncated && <Message>Preview limited to the first 512 KB.</Message>}
  </>;
}
