import { invoke } from "@tauri-apps/api/core";
import { useEffect, useMemo, useState } from "react";
import { renderMarkdown } from "../../markdown.js";
import { requirePageKey } from "./pageKey.js";
import { Message, type RequestContext } from "./workspace.js";
import "./editorPreview.css";

export const mediaPath = /\.(?:png|jpe?g|gif|webp|pdf)$/i;

interface Page {
  encoded: string;
  mime: "image/png" | "image/jpeg" | "image/gif" | "image/webp";
  pages: number;
}

function usePage({ active, repository, revision }: RequestContext, path: string, page: number) {
  const [result, update] = useState<{ data?: Page; error?: string; key: string }>();
  const key = JSON.stringify([repository, revision, path, page]);
  useEffect(() => {
    if (!active) return;
    let current = true;
    async function fetchPage() {
      try {
        const data = await invoke<Page>("workspace_media", { repository, pageKey: requirePageKey(), path, page });
        if (current) update({ data, key });
      } catch (err) {
        if (current) update({ error: String(err), key });
      }
    }
    if (!window.__CODY_WORKBENCH_PAGE__) window.addEventListener("cody-workbench-ready", fetchPage, { once: true });
    void fetchPage();
    return () => {
      current = false;
      window.removeEventListener("cody-workbench-ready", fetchPage);
    };
  }, [key, active, path, repository, page]);
  return result?.key === key ? result : { data: undefined, error: undefined };
}

function Raster({ data, path, zoom }: { data: Page; path: string; zoom: number }) {
  const [failed, fail] = useState(false);
  if (failed || !/^image\/(png|jpeg|gif|webp)$/.test(data.mime)) return <Message error>Cannot decode image</Message>;
  return <img src={"data:" + data.mime + ";base64," + data.encoded} alt={path}
    style={zoom ? { width: zoom + "%" } : { maxWidth: "100%", maxHeight: "100%" }} onError={() => fail(true)}/>;
}

export function MediaPreview({ context, path }: { context: RequestContext; path: string }) {
  const [page, show] = useState(1);
  const [zoom, scale] = useState(0);
  const { data, error } = usePage(context, path, page);
  return <section className="wb-editor" aria-label="Media preview">
    <div className="ide-breadcrumbs">
      <bdi className="ide-trail">{path}</bdi>
      {data && data.pages > 1 && <>
        <button type="button" disabled={page <= 1} onClick={() => show(page - 1)}>Previous page</button>
        <span>{page} / {data.pages}</span>
        <button type="button" disabled={page >= data.pages} onClick={() => show(page + 1)}>Next page</button>
      </>}
      {error && page > 1 && <button type="button" onClick={() => show(1)}>First page</button>}
      <select aria-label="Preview width" value={zoom} onChange={event => scale(Number(event.target.value))}>
        <option value={0}>Fit</option>
        {[50, 100, 150, 200, 300].map(width => <option key={width} value={width}>{width}%</option>)}
      </select>
    </div>
    <div className="editor-raster" key={page}>
      {data ? <Raster key={context.revision} data={data} path={path} zoom={zoom}/> :
        <Message error={!!error}>{error || "Opening preview…"}</Message>}
    </div>
  </section>;
}

function Markdown({ value }: { value: string }) {
  const [text, render] = useState(value);
  useEffect(() => {
    const timer = setTimeout(() => render(value), 180);
    return () => clearTimeout(timer);
  }, [value]);
  const rendered = useMemo(() => renderMarkdown(text.replaceAll("\r\n", "\n")), [text]);
  return <article aria-label="Markdown preview" className="editor-markdown">{rendered}</article>;
}

export function useMarkdown(path: string, text: string, truncated: boolean) {
  const [open, toggle] = useState(false);
  const supported = !truncated && /\.(?:md|mdx|markdown)$/i.test(path);
  return {
    button: supported && <button type="button" aria-pressed={open} onClick={() => toggle(!open)}>
      {open ? "Hide Markdown preview" : "Show Markdown preview"}
    </button>,
    pane: supported && open && <Markdown value={text}/>,
  };
}
