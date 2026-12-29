import { useState } from "react";
import { Braces, Send, Waypoints } from "lucide-react";
import type { ToolProps } from "./developerTools.js";
import { CopyText, runShortcut, useDataCommand } from "./DataTools.js";

import { blank, type Draft, methods, canSendBody, resolveRequest } from "./apiRequests.js";
import { RequestLibrary, useEnvironments } from "./RequestLibrary.js";

interface Reply {
  status: number;
  reason: string;
  headers: [string, string][];
  body: string;
  binary: boolean;
  truncated: boolean;
  millis: number;
  bytes: number;
}

function formatJson(value: string) {
  try { return JSON.stringify(JSON.parse(value), null, 2); }
  catch { return undefined; }
}

function ResponsePanel({ reply }: { reply: Reply }) {
  const [tab, select] = useState("Body");
  const [raw, toggle] = useState(false);
  const [pretty] = useState(() => reply.truncated || reply.binary ? undefined : formatJson(reply.body));
  const headers = reply.headers.map(([name, value]) => name + ": " + value).join("\n");
  const body = raw ? reply.body : pretty ?? reply.body;
  const displayed = tab === "Headers" ? headers : body;
  return <section aria-label="Response">
    <div className="data-row">
      <strong className={reply.status >= 400 ? "data-failed" : "data-code"}>{reply.status} {reply.reason}</strong>
      <small>{reply.millis} ms · {reply.bytes.toLocaleString()} bytes{reply.truncated ? " shown" : ""}</small>
      <CopyText text={displayed}/>
    </div>
    <div className="data-row">
      {["Body", "Headers"].map(name => <button type="button" key={name} aria-pressed={tab === name} onClick={() => select(name)}>{name}</button>)}
      {tab === "Body" && pretty !== undefined && <button type="button" onClick={() => toggle(!raw)}>{raw ? "Format JSON" : "View raw"}</button>}
    </div>
    {reply.truncated && <p role="status">Response limited to the first 1 MiB.</p>}
    {displayed ? <pre tabIndex={0}>{displayed}</pre> :
      <p>{tab === "Headers" ? "No response headers." : reply.binary ? "Binary response. No text preview." : "Empty response body."}</p>}
  </section>;
}

function RequestBody({ draft, change }: { draft: Draft; change: (patch: Partial<Draft>) => void }) {
  if (!canSendBody(draft)) return null;
  return <>
    <div className="data-row"><strong>{draft.graph ? "GraphQL operation" : "Request body"}</strong></div>
    <textarea aria-label={draft.graph ? "GraphQL operation" : "Request body"} rows={5} autoComplete="off" autoCorrect="off" spellCheck={false}
      placeholder={draft.graph ? "query { viewer { name } }" : "JSON or plain text"}
      value={draft.body} onChange={event => change({ body: event.target.value })}/>
    {draft.graph && <>
      <div className="data-row"><strong>GraphQL variables</strong></div>
      <textarea aria-label="GraphQL variables" rows={3} autoComplete="off" spellCheck={false} placeholder='{"id":"{{id}}"}'
        value={draft.variables} onChange={event => change({ variables: event.target.value })}/>
    </>}
  </>;
}

function Editor({ draft, change, pending, send }: {
  draft: Draft; change: (patch: Partial<Draft>) => void; pending?: boolean; send: () => void;
}) {
  const { method, url, headers, graph } = draft;
  return <fieldset disabled={pending} onKeyDown={event => runShortcut(event, send)}>
    <div className="data-row">
      <button type="button" aria-pressed={!graph} onClick={() => change({ graph: false })}>HTTP</button>
      <button type="button" aria-pressed={graph} onClick={() => change({ graph: true })}>GraphQL</button>
    </div>
    <div className="data-row">
      {graph ? <small>POST</small> :
        <select aria-label="Method" value={method} onChange={event => change({ method: event.target.value })}>
          {methods.map(name => <option key={name}>{name}</option>)}
        </select>}
      <input type="text" inputMode="url" aria-label="Request URL" placeholder="https://api.example.com" autoComplete="off"
        spellCheck={false} value={url} onChange={event => change({ url: event.target.value })}/>
      <button type="button" className="data-primary" title="Send (⌘Enter or Ctrl+Enter)" disabled={!url.trim()} onClick={send}>
        <Send size={13}/>{pending ? "Sending…" : "Send"}
      </button>
    </div>
    <p>HTTPS or local HTTP · Redirects off · Templates saved only on request</p>
    <div className="data-row">
      <strong>Request headers</strong>
      {!graph && canSendBody(draft) && !/^\s*content-type\s*:/im.test(headers) && <button type="button"
        onClick={() => change({ headers: (headers.trimEnd() + "\nContent-Type: application/json").trimStart() })}>
        <Braces size={13}/>Add JSON header
      </button>}
    </div>
    <textarea aria-label="Request headers" rows={3} autoComplete="off" autoCorrect="off" spellCheck={false}
      placeholder="Accept: application/json" value={headers} onChange={event => change({ headers: event.target.value })}/>
    <RequestBody draft={draft} change={change}/>
  </fieldset>;
}

function RequestPanel({ clear, repository }: { clear: () => void; repository: string | null }) {
  const [draft, update] = useState(blank);
  const environment = useEnvironments();
  const [error, fail] = useState("");
  const [submitted, remember] = useState<{ draft: Draft; values: string }>();
  const response = useDataCommand<Reply>("rest_send");
  const previous = submitted && (draft !== submitted.draft || submitted.values !== environment.text);
  function change(patch: Partial<Draft>) { update({ ...draft, ...patch }); fail(""); }
  function send() {
    if (response.pending || !draft.url.trim()) return;
    try {
      const request = resolveRequest(draft, environment.text);
      fail("");
      remember({ draft, values: environment.text });
      void response.run({ request });
    } catch (error) { fail(String(error)); }
  }
  return <section className="data-tools" aria-label="REST client">
    <div className="data-row">
      <Waypoints size={16}/><strong>REST client</strong>
      <button type="button" disabled={response.pending} onClick={clear}>Clear all</button>
    </div>
    <fieldset disabled={response.pending}>
      <RequestLibrary draft={draft} repository={repository} load={request => { update(request); fail(""); }}/>
      {environment.panel}
    </fieldset>
    <Editor draft={draft} change={change} pending={response.pending} send={send}/>
    {error && <p role="alert">{error}</p>}
    {response.pending && <p role="status">Waiting for response…</p>}
    {(response.data || response.error) && previous && <p role="status">Previous response · request or environment changed</p>}
    {response.error && <p role="alert">{response.error}</p>}
    {response.data && <ResponsePanel reply={response.data}/>}
    {!response.pending && !response.data && !response.error && <p>Use Send or ⌘Enter / Ctrl+Enter to inspect the response.</p>}
  </section>;
}

export function RestClient({ repository }: ToolProps) {
  const [revision, update] = useState(0);
  return <RequestPanel key={JSON.stringify([repository, revision])} repository={repository} clear={() => update(n => n + 1)}/>;
}
