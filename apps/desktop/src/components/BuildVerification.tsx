import { useState } from "react";
import type { TranscriptItem } from "../types.js";
import type { ReadArtifact } from "./ArtifactActions.js";

type Status = NonNullable<TranscriptItem["verification"]>;
const labels = { verified: "Verified", unverified: "Unverified", blocked: "Blocked", failed: "Failed" };
const colors = { verified: "success", unverified: "text-secondary", blocked: "warning-text", failed: "danger-text" };

type Row = Record<string, unknown>;
const entries = (value: unknown): Row[] =>
  Array.isArray(value) ? value.filter(row => row && typeof row === "object") : [];

// Show only evidence fields. The chronicle can also contain source, arguments,
// tool results, and the objective, none of which belong in a check summary.
function describeChecks(bytes: Uint8Array, status: Status): string {
  const receipt = JSON.parse(new TextDecoder().decode(bytes)) as Row;
  if (receipt.verification_status !== status) return "The saved result differs from the live report.";
  const tree = typeof receipt.verification_tree === "string" ? receipt.verification_tree : "";
  const target = /^[0-9a-f]{12,}$/i.test(tree) ? `Tree ${tree.slice(0, 12)}` : "No tree identifier";
  const required = Array.isArray(receipt.required_checks) ? receipt.required_checks.length : 0;
  const native = entries(receipt.actions).filter(action => typeof action.check_request === "string");
  const external = entries(receipt.verification);
  const passed = native.filter(action => {
    const result = action.command_result as Row | undefined;
    return tree && action.outcome === "succeeded" && result?.test_passed === true &&
      result.exit_code === 0 && result.timed_out !== true &&
      (result.hosted_auto_candidate_tree ?? result.hosted_critique_candidate_tree) === tree;
  }).length + external.filter(check => tree && check.result === true && check.closed === true &&
    check.start_tree === tree && check.end_tree === tree).length;
  return `${target} · ${required} requested · ${passed} of ${native.length + external.length} attempts passed on this tree`;
}

export function BuildVerification({ item, status, read }: {
  item: TranscriptItem; status: Status; read?: ReadArtifact;
}) {
  const [details, setDetails] = useState<string>();
  const [busy, setBusy] = useState(false);
  const artifact = item.verificationChronicle;
  const color = `var(--cody-${colors[status]})`;
  async function load() {
    if (!artifact || !read || busy || details) return;
    if (artifact.byte_length > 4 * 1024 * 1024) {
      setDetails("Check details exceed the 4 MiB preview limit.");
      return;
    }
    setBusy(true);
    try { setDetails(describeChecks(await read(artifact), status)); }
    catch { setDetails("Check details are unavailable."); }
    finally { setBusy(false); }
  }
  return <section aria-label="Build verification" style={{
    borderInlineStart: `3px solid ${color}`, paddingInlineStart: 12, fontSize: 13,
    color: "var(--cody-text-secondary)", lineHeight: 1.55,
  }}>
    <strong style={{ color }}>Final tree · {labels[status]}</strong>
    <div>{item.text}</div>
    {artifact && read && <details onToggle={event => { if (event.currentTarget.open) void load(); }}>
      <summary style={{ cursor: "pointer" }}>Check details</summary>
      <div>{busy ? "Loading checks…" : details}</div>
    </details>}
  </section>;
}
