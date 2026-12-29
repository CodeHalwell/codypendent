import { Braces, Check, ChevronDown, CircleAlert, LoaderCircle, RefreshCw, Search, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type { Language } from "./useLanguage.js";
import type { Server } from "./client.js";
import "./language.css";

function ServerRow({ entry, language }: { entry: Server; language: Language }) {
  const selected = !!language.connection && language.server?.id === entry.id;
  const choose = entry.matches && entry.available && !language.doc?.truncated;
  const detail = entry.available ? entry.source : "Not found";
  const body = <>
    <span><strong>{entry.name}</strong><small>{entry.languages.join(", ")}</small></span>
    <span data-ready={entry.available}>{selected && <Check size={14} />} {detail}</span>
  </>;
  if (choose) return <button type="button" className="lsp-entry" aria-pressed={selected}
    title={"Use " + entry.name + " for this language"} onClick={() => language.choose(entry)}>{body}</button>;
  return <div className="lsp-record">
    <div className="lsp-entry">{body}</div>
    {!entry.available && <code>{entry.install || entry.binary}</code>}
  </div>;
}

function ServerList({ language }: { language: Language }) {
  const { server, info, enabled, matches, doc } = language;
  const [filter, setFilter] = useState("");
  const servers = info.catalogue?.servers ?? [];
  const term = filter.toLowerCase().trim();
  const others = servers.filter(entry => !entry.matches || term).filter(entry =>
    [entry.id, entry.name, entry.binary, ...entry.languages].join(" ").toLowerCase().includes(term));
  const count = servers.filter(entry => entry.available).length;
  const available = !!server?.available && !doc?.truncated;
  return <>
    <header>
      <strong>Language servers</strong>
      <button type="button" className="wb-icon" title="Refresh language servers" aria-label="Refresh language servers" onClick={info.refresh}>
        <RefreshCw size={15} />
      </button>
      <button type="button" className="wb-icon" aria-label="Close language servers" onClick={() => language.setShow(false)}><X size={15}/></button>
    </header>
    <div className="lsp-summary">
      <span>{count} of {servers.length} detected</span>
      {enabled ? <button type="button" onClick={() => language.setEnabled(false)}>Turn off for workspace</button>
        : available && <button type="button" className="lsp-enable" onClick={() => language.choose(server)}>Enable for workspace</button>}
    </div>
    {language.failure && <p role="alert">{language.failure}</p>}
    {info.error && <p role="alert">{info.error}</p>}
    {info.catalogue?.warning && <p role="alert">{info.catalogue.warning}</p>}
    {!enabled && <p>Enable only in a trusted workspace. Language servers can run project tools. Access lasts until you leave this workspace.</p>}
    {doc?.truncated && <p>This preview is too large for language services.</p>}
    <label className="lsp-search"><Search size={14}/><input type="search" placeholder="Find a server or language" aria-label="Find a language server"
      value={filter} onChange={e => setFilter(e.target.value)} /></label>
    <div className="lsp-list wb-scroll">
      {!term && matches.length > 0 && <><h4>Current file</h4>
        {matches.map(entry => <ServerRow key={entry.id} entry={entry} language={language} />)}</>}
      {!term && doc && !matches.length && <p>No server is registered for this file type.</p>}
      <h4>{term ? "Search results" : "Other servers"}</h4>
      {others.map(entry => <ServerRow key={entry.id} entry={entry} language={language} />)}
      {!others.length && term && <p>No matching server</p>}
    </div>
    {info.catalogue?.configPath && <details>
      <summary>Connect another server</summary>
      <p>Define a local stdio server here, then refresh the list.</p>
      <code>{info.catalogue.configPath}</code>
      <pre>{JSON.stringify({ servers: [{ id: "example", name: "Example", command: "/absolute/path/to/server", args: ["--stdio"], languages: { example: [".example"] } }] }, null, 2)}</pre>
    </details>}
  </>;
}

export function ServerMenu({ language }: { language: Language }) {
  const { server, show, setShow, starting, connection, failure } = language;
  const host = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!show) return;
    const close = (e: PointerEvent) => { if (!host.current?.contains(e.target as Node)) setShow(false); };
    const escape = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      e.stopPropagation();
      setShow(false);
      host.current?.querySelector("button")?.focus();
    };
    document.addEventListener("pointerdown", close);
    document.addEventListener("keydown", escape, true);
    return () => {
      document.removeEventListener("pointerdown", close);
      document.removeEventListener("keydown", escape, true);
    };
  }, [show, setShow]);
  const Icon = failure ? CircleAlert : starting ? LoaderCircle : Braces;
  return <div className="lsp-menu" ref={host}>
    <button type="button" aria-label="Language servers" title={failure || server?.name || "Language servers"}
      aria-expanded={show} data-active={!!connection} onClick={() => setShow(!show)}>
      <Icon size={15} /><span>{server && (starting || connection) ? server.name : "LSP"}</span><ChevronDown size={13} />
    </button>
    {show && <section className="lsp-popover" role="dialog" aria-label="Language servers"><ServerList language={language} /></section>}
  </div>;
}
