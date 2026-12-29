import { useCallback, useEffect, useRef, useState } from "react";
import { catalogue, LanguageSession, type Catalogue, type Document, type Method, type Problem, type Server, type Target } from "./client.js";

type Connection = { path: string; session: LanguageSession; capabilities: Method[] };
type Selection = { [language: string]: string };
const noProblems: Problem[] = [];
const noSymbols: Target[] = [];

function useCatalogue(repository: string, path: string, primary: boolean) {
  const [revision, refresh] = useState(0);
  const [data, set] = useState<{ path: string; catalogue?: Catalogue; error?: string }>();
  useEffect(() => {
    if (!primary) return;
    let current = true;
    Promise.resolve().then(() => catalogue(repository, path)).then(response => {
      if (current && response?.servers) set({ path, catalogue: response });
    }).catch(error => { if (current) set({ path, error: String(error) }); });
    return () => { current = false; };
  }, [repository, path, revision, primary]);
  return { ...(data?.path === path ? data : {}), refresh: () => { set(undefined); refresh(n => n + 1); } };
}

function useSession(repository: string, doc: Document | undefined, server?: string) {
  const [connection, setConnection] = useState<Connection>();
  const [diagnostics, setDiagnostics] = useState<{ value: string; items: Problem[] }>();
  const [outline, setOutline] = useState<{ value: string; items: Target[] }>();
  const [failure, setFailure] = useState("");
  const documentRef = useRef(doc);
  documentRef.current = doc;
  const path = doc?.path;
  useEffect(() => {
    setFailure("");
    setConnection(undefined);
    setDiagnostics(undefined);
    setOutline(undefined);
    if (!server || !path || !documentRef.current) return;
    let current = true;
    let client: LanguageSession | undefined;
    const fail = (error: unknown) => {
      if (!current) return;
      setFailure(String(error));
      setConnection(undefined);
      client?.close();
    };
    const start = async () => {
      const session = new LanguageSession(documentRef.current!.value);
      client = session;
      const capabilities = await session.start(repository, path, server, event => {
        if (event.type === "error") return fail(event.message);
        if (current) setDiagnostics({ value: session.value, items: event.items });
      });
      if (current) setConnection({ path, session, capabilities });
    };
    void start().catch(fail);
    return () => { current = false; client?.close(); };
  }, [repository, path, server]);

  const value = doc?.value;
  useEffect(() => {
    if (!connection || path !== connection.path || value === undefined) return;
    let current = true;
    const timer = window.setTimeout(() => {
      connection.session.update(value, connection.capabilities.includes("symbols")).then(items => {
        if (current && items) setOutline({ value, items });
      }).catch(() => { if (current) setOutline(undefined); });
    }, 280);
    return () => { current = false; window.clearTimeout(timer); };
  }, [connection, path, value]);
  const live = !!server && connection?.path === path && !!connection;
  return {
    connection: live ? connection : undefined, failure,
    problems: live && diagnostics && diagnostics.value === value ? diagnostics.items : noProblems,
    symbols: live && outline && outline.value === value ? outline.items : noSymbols,
  };
}

export function useLanguage(repository: string, path: string | null, primary = true) {
  const [document, setDocument] = useState<Document>();
  const [enabled, setEnabled] = useState(false);
  const [preferred, setPreferred] = useState<Selection>({});
  const [show, setShow] = useState(false);
  const info = useCatalogue(repository, path ?? "", primary);
  const matches = info.catalogue?.servers.filter(server => server.matches) ?? [];
  const key = matches[0]?.languageId || path || "";
  const available = matches.filter(server => server.available);
  const server = available.find(entry => entry.id === preferred[key]) ?? available.at(0) ?? matches.at(0);
  const doc = document?.path === path ? document : undefined;
  const id = enabled && server?.available && doc && !doc.truncated ? server.id : undefined;
  const service = useSession(repository, doc, id);
  const choose = (entry: Server) => {
    setPreferred(current => ({ ...current, [key]: entry.id }));
    setEnabled(true);
    setShow(false);
  };
  const onText = useCallback((value?: string, truncated = false) => {
    setDocument(path && value !== undefined ? { path, value, truncated } : undefined);
  }, [path]);
  return { ...service, server, info, enabled, setEnabled, choose, matches, doc, show, setShow, onText,
    starting: !!id && !service.connection && !service.failure };
}

export type Language = ReturnType<typeof useLanguage>;
