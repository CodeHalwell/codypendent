import { useState } from "react";
import { RotateCcw, GitFork } from "lucide-react";
import { clearTests, requestRepair, testLabel, useEvidence, type Target } from "./testEvidence.js";

interface Props {
  repository: string;
  disabled: boolean;
  approve: (request: Target) => void;
  onAgents?: () => void;
}

const result = (passed: boolean) => passed ? "Passed" : "Failed";

export function TestProof({ repository, disabled, approve, onAgents }: Props) {
  const recent = useEvidence(repository);
  const [index, select] = useState("");
  const row = recent.find(r => testLabel(r.test) === index) ?? recent[0];
  if (!row) return null;
  const { test, previous, latest } = row;
  function repair() {
    requestRepair(repository, test);
    onAgents?.();
  }
  return <section className="dev-result" aria-label="Recent test runs">
    <div className="dev-row">
      <select aria-label="Recent tests" disabled={disabled} value={testLabel(test)}
        style={{ minWidth: 0, maxWidth: "100%", flex: 1 }} onChange={e => select(e.target.value)}>
        {recent.map(({ test }) => <option key={testLabel(test)}>{testLabel(test)}</option>)}
      </select>
      <button type="button" disabled={disabled} onClick={() => clearTests(repository)}>Clear history</button>
    </div>
    <div className="dev-row">
      {previous && <span title={new Date(previous.at).toLocaleString()}>{result(previous.passed)} →</span>}
      <strong data-state={latest.passed ? "passed" : "failed"}>{result(latest.passed)}</strong>
      <small>{new Date(latest.at).toLocaleString()}</small>
      <button type="button" disabled={disabled} onClick={() => { select(""); approve(test); }}>
        <RotateCcw size={13}/> Rerun exact test
      </button>
      {!latest.passed && onAgents && <button type="button" className="dev-primary" disabled={disabled} onClick={repair}>
        <GitFork size={13}/> Prepare isolated fix
      </button>}
    </div>
    <p>Last recorded on this checkout. Only test names, paths, settings and outcomes are saved.</p>
  </section>;
}
