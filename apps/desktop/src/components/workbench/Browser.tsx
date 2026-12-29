import { useEffect, useRef, useState, type FormEvent } from "react";
import { usePagePreview } from "./usePagePreview.js";
import { ArrowLeft, ArrowRight, ArrowUpRight, Globe2, Info, MessageSquarePlus, Monitor, RotateCw } from "lucide-react";
import { PopOut } from "./PanelWindows.js";
import { VisualReview, type VisualProps } from "./VisualReview.js";
import { LiveBrowser } from "./LiveBrowser.js";
import "./browser.css";

interface Page { url: string; local: boolean }
interface History { entries: Page[]; index: number }

const localHost = /^(localhost|127\.0\.0\.1)(?::\d+)?(?:[/?#]|$)/i;
const unsafeAddress = "Use an HTTPS address or a local server on localhost or 127.0.0.1.";

function parseAddress(input: string): Page {
  const raw = input.trim();
  if (!raw || /[\u0000-\u001f\\]/.test(raw)) throw new Error(unsafeAddress);
  const explicit = /^https?:\/\//i.test(raw);
  if (!explicit && !localHost.test(raw) && !/^[^/:?#@]+\.[^/:?#@]+(?::\d+)?(?:[/?#]|$)/.test(raw)) {
    throw new Error(unsafeAddress);
  }
  const address = explicit ? raw : (localHost.test(raw) ? "http://" : "https://") + raw;
  let url: URL;
  try { url = new URL(address); } catch { throw new Error(unsafeAddress); }
  if (url.username || url.password) throw new Error("Remove the username or password from the address.");
  const local = url.hostname === "localhost" || url.hostname === "127.0.0.1";
  if ((!local && url.protocol !== "https:") || url.port === "0" || url.href.length > 4096) {
    throw new Error(unsafeAddress);
  }
  return { url: url.href, local };
}

function displayPage(page: Page | undefined, url: string) {
  if (!url) return page;
  try { return parseAddress(url); } catch { return page; }
}

function Start({ suggest }: { suggest: (address: string) => void }) {
  return <div className="wb-preview-start">
    <div className="wb-preview-symbol" aria-hidden><Globe2 size={26} strokeWidth={1.5} /></div>
    <h3>Preview a page</h3>
    <p>Enter a local development server or an HTTPS address above.</p>
    <div className="wb-preview-suggestions">
      {["localhost:3000", "localhost:5173"].map((address) =>
        <button type="button" key={address} onClick={() => suggest(address)}>{address}</button>
      )}
    </div>
  </div>;
}

interface Props extends VisualProps {
  onInspect: (url: string) => void;
  sessionId?: string | null;
  active?: boolean;
  initialAddress?: string;
}

export function Browser({ onInspect, active = true, sessionId = null, initialAddress, ...visual }: Props) {
  const [review, show] = useState<{ url: string; owner: string | null }>();
  if (review && review.owner !== sessionId) show(review.owner ? undefined : { ...review, owner: sessionId });
  return <>
    <div className="wb-manual-preview" hidden={!!review}>
      <LiveBrowser active={active && !review} sessionId={sessionId}>
        <Preview initialAddress={initialAddress} onInspect={onInspect} review={url => show({ url, owner: sessionId })}/>
      </LiveBrowser>
    </div>
    {review && <div className="wb-preview"><VisualReview {...visual} sessionId={sessionId} url={review.url} close={() => show(undefined)}/></div>}
  </>;
}

function Preview({ onInspect, review, initialAddress }: Pick<Props, "onInspect" | "initialAddress"> & { review: (url: string) => void }) {
  const input = useRef<HTMLInputElement>(null);
  const [address, setAddress] = useState(initialAddress ?? "");
  const [history, setHistory] = useState<History>(() => {
    try { if (initialAddress) return { entries: [parseAddress(initialAddress)], index: 0 }; }
    catch { /* The address bar can be corrected. */ }
    return { entries: [], index: -1 };
  });
  const [error, setError] = useState("");
  const [revision, setRevision] = useState(0);
  const submitted = history.entries[history.index];
  const { native, element, status, act } = usePagePreview(submitted?.url, revision);
  const current = displayPage(submitted, status.url);
  const previous = useRef(current?.url);
  useEffect(() => {
    if (current && previous.current !== current.url) {
      const last = previous.current;
      previous.current = current.url;
      setAddress(old => old === last ? current.url : old);
    }
  }, [current?.url]);

  useEffect(() => {
    const open = (event: Event) => {
      const url = (event as CustomEvent).detail;
      if (typeof url !== "string") return;
      try { visit([parseAddress(url)], 0); }
      catch { setError(unsafeAddress); }
    };
    window.addEventListener("cody-browser-open", open);
    return () => window.removeEventListener("cody-browser-open", open);
  }, []);

  function visit(entries: Page[], index: number) {
    setAddress(entries[index].url);
    setHistory({ entries, index });
    setError("");
    setRevision((value) => value + 1);
  }

  function navigate(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    try {
      const page = parseAddress(address);
      if (native) { visit([page], 0); return; }
      if (page.url === current?.url) {
        visit(history.entries, history.index);
        return;
      }
      const entries = [...history.entries.slice(0, history.index + 1), page].slice(-100);
      visit(entries, entries.length - 1);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : unsafeAddress);
    }
  }

  return <section className="wb-preview" aria-label="Browser preview">
    <form className="wb-preview-bar" onSubmit={navigate}>
      <PopOut panel="browser" address={current?.url}/>
      <button type="button" aria-label="Back" title="Back" disabled={native ? !status.back : history.index <= 0}
        onClick={() => native ? act("back") : visit(history.entries, history.index - 1)}><ArrowLeft size={15} /></button>
      <button type="button" aria-label="Forward" title="Forward" disabled={native ? !status.forward : history.index + 1 >= history.entries.length}
        onClick={() => native ? act("forward") : visit(history.entries, history.index + 1)}><ArrowRight size={15} /></button>
      <button type="button" aria-label="Refresh page" title="Refresh page" disabled={!current}
        onClick={() => native ? act("reload") : visit(history.entries, history.index)}><RotateCw size={14} /></button>
      <div className="wb-preview-address">
        <input type="text" inputMode="url" aria-label="Page address" placeholder="Enter a URL" value={address}
          spellCheck={false} autoComplete="off" autoCapitalize="none" ref={input}
          aria-invalid={Boolean(error)} aria-describedby={error ? "wb-address-error" : undefined}
          onFocus={(event) => event.currentTarget.select()}
          onChange={(event) => { setAddress(event.target.value); setError(""); }}
          onKeyDown={(event) => {
            if (event.key === "Escape") { setAddress(current?.url ?? ""); setError(""); }
          }} />
        <button type="submit" aria-label="Go" title="Go" disabled={!address.trim()}><ArrowUpRight size={15} /></button>
      </div>
    </form>
    {error && <div role="alert" id="wb-address-error">{error}</div>}
    {current ? <>
      {native ? <div ref={element} className="wb-webkit" role="region" aria-label="Page preview" aria-busy={status.loading}>
        {status.error && <div className="wb-preview-start">
          <h3>Couldn’t load this page</h3>
          <p role="alert">{status.error}</p>
          <button type="button" onClick={() => act("reload")}>Try again</button>
        </div>}
      </div> : <iframe title="Page preview" key={revision} sandbox="allow-scripts"
        referrerPolicy="no-referrer" {...{ credentialless: "" }} src={current.url} />}
      <div className="wb-preview-footer">
        {native && status.loading && <span role="status">Loading…</span>}
        {current.local
          ? <>
            <Monitor size={13} aria-hidden />
            <span title="Allow this host and port in policy.toml before sending.">Build mode · {new URL(current.url).host}</span>
            <button type="button" disabled={!!status.error || status.loading} onClick={() => review(current.url)}>Point and fix</button>
            <button type="button" disabled={!!status.error || status.loading} title={"Add " + current.url + " to the draft"} onClick={() => onInspect(current.url)}>
              <MessageSquarePlus size={14} />Ask agent
            </button>
          </>
          : <><Info size={13} aria-hidden /><span>{native ? "Private browser" : "Some sites block embedded previews."}</span></>}
      </div>
    </> : <Start suggest={(value) => { setAddress(value); setError(""); input.current?.focus(); }} />}
  </section>;
}
