import { useState } from "react";
import { createRoot } from "react-dom/client";
import { mockIPC } from "@tauri-apps/api/mocks";
import "../../src/theme.css";
import { Everywhere } from "../../src/components/workbench/Everywhere.js";
import { useDiscoveryBuffers } from "../../src/components/workbench/discoveryBuffers.js";
import { qualified, type Site } from "../../src/components/workbench/useDiscovery.js";

const root = "/fixture/client";
const drafts = [{ path: "src/retry.ts", text: "function withRetry() {}" }];
const sites: Site[] = [
  { name: "withRetry", kind: "function", path: "src/retry.ts", line: 42 },
  { name: "renewSession", kind: "method", path: "src/auth.ts", line: 74 },
  { name: "retryAfterTimeout", kind: "test", path: "tests/auth.test.ts", line: 167 },
  { name: "delay", kind: "function", path: "src/delay.ts", line: 7 },
  { name: "nextBackoff", kind: "function", path: "src/retry.ts", line: 12 },
];
const link = (i: number, relation: string, via?: string) => ({
  site: sites[i], evidence: via ? "two syntax hops" : "import or qualified path", relation, via,
});
const edges = [
  [link(1, "called by"), link(2, "possible test", "renewSession"), link(3, "calls"), link(4, "calls")],
  [link(2, "possible test"), link(0, "calls")],
  [link(1, "calls")],
  [link(0, "called by")],
  [link(0, "called by")],
];
const entries = sites.map((site, i) => ({ site, reasons: ["identifier", "source terms"], links: edges[i] }));

window.__CODY_WORKBENCH_PAGE__ = "demo";
mockIPC((command, payload) => {
  if (command === "workspace_folders") return ["/fixture/server"];
  if (command === "workspace_file_index") return { paths: sites.map(site => site.path) };
  if (command === "workspace_definitions") return { symbols: sites.map(site => ({ ...site, line: site.line - 1, character: 0 })) };
  if (command !== "workspace_discover") return;
  const args = payload as { query: string; buffers?: { path: string }[]; semantic: boolean };
  const hits = args.query.includes("#") ? entries.filter(hit => qualified(hit.site) === args.query) : entries;
  const paths = args.buffers?.map(b => b.path) ?? [];
  return {
    result: { total: hits.length, entries: hits, ranking: "synthetic preview" },
    scan: { files: 4, symbols: entries.length, reused: 0, skipped: 0, syntax_errors: 0, snapshot: "fixture",
      vectors: args.semantic ? 5 : 0, buffers: paths.length, buffer_paths: paths },
  };
}, { shouldMockEvents: true });

function Demo() {
  const [show, display] = useState(true);
  const [output, report] = useState("");
  useDiscoveryBuffers(root, drafts);
  return <main style={{ padding: 20, font: "14px var(--cody-font)" }}>
    <strong>Code search fixture · synthetic data</strong>{" "}
    <button type="button" onClick={() => display(true)}>Open code search</button>
    <pre>{output}</pre>
    {show && <Everywhere repository={root} entries={[]} discover close={() => display(false)}
      run={report} ask={report} open={(path, point) => report(path + "/" + point.path + ":" + (point.line + 1))}/>}
  </main>;
}
createRoot(document.getElementById("root")!).render(<Demo/>);
