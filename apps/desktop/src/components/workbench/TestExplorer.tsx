import { useState } from "react";
import { Play } from "lucide-react";
import {
  Approve,
  Report,
  useCatalog,
  useRunner,
  type Run,
  type Runner,
  type TestFile,
  type ToolProps,
} from "./developerTools.js";
import { Message, Refresh } from "./workspace.js";

import { TestProof } from "./TestProof.js";

type TestProps = ToolProps & { onAgents?: () => void };

interface Props {
  file: TestFile;
  disabled: boolean;
  query: string;
  open?: ToolProps["onOpenFile"];
  start: (name: string, runner: Runner) => void;
}

function Suite({ file, disabled, query, open, start }: Props) {
  const [runner, choose] = useState(file.runner);
  const supported: Runner[] = file.path.endsWith(".rs")
    ? ["cargo"]
    : file.path.endsWith(".py")
      ? ["unittest", "pytest"]
      : ["vitest", "node"];
  const match = file.path.toLowerCase().includes(query);
  const cases = match ? file.cases : file.cases.filter((item) => item.name.toLowerCase().includes(query));
  if (!match && !cases.length) return null;
  return (
    <details className="dev-suite" open={!!query || undefined}>
      <summary>
        <bdi>{file.path}</bdi> · {cases.length || "File"}
      </summary>
      <div className="dev-row">
        <select
          aria-label={"Runner for " + file.path}
          value={runner}
          disabled={disabled}
          onChange={(e) => choose(e.target.value as Runner)}
        >
          {supported.map((name) => (
            <option value={name} key={name}>
              {name}
            </option>
          ))}
        </select>
        {runner !== "cargo" && (
          <button type="button" disabled={disabled} onClick={() => start("", runner)}>
            <Play size={13} />
            Run file
          </button>
        )}
      </div>
      {cases.map(({ name, line }) => (
        <div key={line} className="dev-case">
          <button type="button" disabled={!open} title={"Open line " + line} onClick={() => open?.(file.path, line)}>
            <bdi>{name}</bdi>
            <small>:{line}</small>
          </button>
          <button type="button" aria-label={"Run " + name} disabled={disabled} onClick={() => start(name, runner)}>
            <Play size={12} />
          </button>
        </div>
      ))}
    </details>
  );
}

function Tests({ repository, active, onAsk, onOpenFile, onAgents }: TestProps & { repository: string }) {
  const { catalog, error, refresh } = useCatalog(repository, active);
  const [pending, confirm] = useState<Run>();
  const [filter, search] = useState("");
  const [coverage, enable] = useState(false);
  const job = useRunner(repository);
  const query = filter.toLowerCase().trim();
  const disabled = job.busy || !!pending;
  return (
    <section className="dev-tools">
      <div className="dev-row">
        <input
          type="search"
          aria-label="Find tests"
          placeholder="Filter tests or files"
          value={filter}
          onChange={(e) => search(e.target.value)}
        />
        <label>
          <input type="checkbox" disabled={disabled} checked={coverage} onChange={(e) => enable(e.target.checked)} /> Coverage
        </label>
        <Refresh label="Discover tests" onClick={refresh} />
      </div>
      <TestProof repository={repository} disabled={disabled} approve={confirm} onAgents={onAgents}/>
      {pending && (
        <Approve
          repository={repository}
          request={pending}
          start={() => {
            void job.start(pending);
            confirm(undefined);
          }}
          cancel={() => confirm(undefined)}
        />
      )}
      <Report job={job} onAsk={onAsk} />
      {error && <Message error>{error}</Message>}
      {!catalog && !error && <Message>Finding tests…</Message>}
      {catalog && (
        <p>
          {catalog.files.length} test files · Python, Node.js, Vitest and Cargo. Dynamic tests run with the file.
          {catalog.truncated ? " Discovery limit reached." : ""}
          {catalog.skipped ? " Skipped " + catalog.skipped + " unreadable entries." : ""}
        </p>
      )}
      {catalog?.files.map((file) => (
        <Suite
          key={file.path}
          file={file}
          query={query}
          open={onOpenFile}
          disabled={disabled}
          start={(name, runner) => confirm({ kind: "test", path: file.path, name, runner, coverage })}
        />
      ))}
    </section>
  );
}

export function TestExplorer(props: TestProps) {
  return props.repository ? (
    <Tests key={props.repository} {...props} repository={props.repository} />
  ) : (
    <Message>Open a repository to discover tests.</Message>
  );
}
