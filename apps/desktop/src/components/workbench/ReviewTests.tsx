import { useState } from "react";
import { ReviewRepair, type Retry } from "./ReviewRepair.js";
import { testLabel, useEvidence, type Target } from "./testEvidence.js";

const suites = {
  node: "node --test", npm: "npm test", python: "python3 -m unittest discover",
  pytest: "python3 -m pytest -q", rust: "cargo test --offline", go: "go test ./...",
};
type Suite = keyof typeof suites;
export type Command = Suite | { test: Target } | { suite: Suite; path: string };
export interface Option { label: string; value: Command; before?: boolean }
type Configuration = { name: string; program: string; args: string; path: string };

function configuration(row: Configuration): Option[] {
  const label = row.program + " " + row.args.trim().replace(/\s+/g, " ");
  const suite = (Object.keys(suites) as Suite[]).find(key => suites[key] === label);
  if (!suite || typeof row.path !== "string" || typeof row.name !== "string") return [];
  return [{ label: row.name + " · " + label + " in " + (row.path || "."), value: { suite, path: row.path } }];
}

function settings(repository: string): Option[] {
  try {
    const rows: Configuration[] = JSON.parse(localStorage.getItem("codypendent.configurations." + repository) ?? "[]");
    return rows.flatMap(configuration);
  } catch { return []; }
}

function useCommands(repository: string, retry?: Retry) {
  const history = useEvidence(repository);
  const recent: Option[] = history.map(({ test, latest }) => ({
    label: testLabel(test), value: { test }, before: latest.passed,
  }));
  const commands: Option[] = (Object.keys(suites) as Suite[]).map(key => ({ label: suites[key], value: key }));
  const options = [...recent, ...settings(repository), ...commands];
  if (!retry) return options;
  const id = JSON.stringify(retry.test.value);
  const first = { ...retry.test, before: undefined };
  return [first, ...options.filter(option => JSON.stringify(option.value) !== id)];
}

type Report = { passed: boolean; output: string };

interface Props {
  repository: string;
  report: Report | null;
  baseline?: Report | null;
  version: string;
  patch: string;
  retry?: Retry;
  objectives: string[];
  busy: boolean;
  run: (action: "apply" | "test" | "compare", suite?: Command) => void;
}

function Apply({ busy, apply }: { busy: boolean; apply: () => void }) {
  const [confirm, setConfirm] = useState(false);
  return <div className="ag-row">
    {confirm ? <>
      <span>Apply this tested patch to your clean working tree?</span>
      <button className="ag-btn" type="button" disabled={busy} onClick={() => setConfirm(false)}>Cancel</button>
      <button className="ag-btn ag-primary" type="button" disabled={busy} onClick={apply}>Confirm apply</button>
    </> : <button className="ag-btn ag-primary" type="button" disabled={busy} onClick={() => setConfirm(true)}>Apply tested patch…</button>}
  </div>;
}

function Results({ repository, version, patch, report, baseline, tested, busy, objectives }: Props & { report: Report; tested: Option }) {
  return <div>
    <p>{tested.label}</p>
    {baseline && <details>
      <summary>HEAD · {baseline.passed ? "Passed" : "Failed"}</summary>
      <pre>{baseline.output}</pre>
    </details>}
    {!baseline && tested.before !== undefined && <span>Last local run {tested.before ? "passed" : "failed"} → </span>}
    {baseline && <span>Candidate · </span>}
    <strong className={report.passed ? "ag-green" : "ag-red"}>{report.passed ? "Tests passed" : "Tests failed"}</strong>
    <pre>{report.output}</pre>
    {!report.passed && !busy && <ReviewRepair objectives={objectives} repository={repository} test={tested} output={report.output} patch={patch} version={version}/>}
  </div>;
}

export function ReviewTests(props: Props) {
  const { repository, run, report, busy, retry } = props;
  const options = useCommands(repository, retry);
  const [selected, set] = useState(() => JSON.stringify(options[0].value));
  const [tested, record] = useState<Option>();
  const current = options.find(o => JSON.stringify(o.value) === selected);
  const verified = report?.passed && current && JSON.stringify(tested?.value) === selected;
  const repair = retry && JSON.stringify(retry.test.value) === selected;
  function check(action: "test" | "compare") {
    if (!current || busy) return;
    record(current);
    run(action, current.value);
  }
  return <>
    <p>Run trusted code only. Tests use a temporary copy of tracked files. Dependencies are not installed.</p>
    {repair && <p className="ag-notice">Previous candidate {retry.version.slice(0, 12)} failed this test.
      {verified ? " The new candidate passed." : " Review the patch before retesting."}</p>}
    <div className="ag-row">
      <select disabled={busy} aria-label="Test command" value={selected} onChange={e => set(e.target.value)}>
        {!current && <option value={selected} disabled>Choose a test</option>}
        {options.map(({ label, value }, i) => <option key={i} value={JSON.stringify(value)}>{label}</option>)}
      </select>
      <button type="button" disabled={busy || !current} className="ag-btn" onClick={() => check("test")}>
        {repair ? "Retest repair" : "Run tests"}
      </button>
      <button type="button" disabled={busy || !current} className="ag-btn" onClick={() => check("compare")}
        title="Run the same command twice in separate temporary copies">Test HEAD and patch</button>
    </div>
    {report && tested && <Results {...props} report={report} tested={tested}/>}
    {verified && <Apply busy={busy} apply={() => run("apply")}/>}
  </>;
}
