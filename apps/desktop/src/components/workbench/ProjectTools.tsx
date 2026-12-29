import { useEffect, useRef, useState, type ReactNode } from "react";
import { Approve, Report, useRunner, useResource, type Command } from "./developerTools.js";
import { Message, Refresh } from "./workspace.js";
import "./project-tools.css";

export type Manifest = {
  path: string;
  manager: string;
  yarn_classic: boolean;
  virtual_workspace: boolean;
  venv: "ready" | "missing" | "blocked" | null;
  tasks: string[];
  packages: { name: string; version: string; dev: boolean; workspace: boolean }[];
};
interface Catalog {
  manifests: Manifest[];
  warnings: string[];
  truncated: boolean;
}

export function command(manifest: Manifest, args: string[]): Command {
  const path = manifest.path.split("/").slice(0, -1).join("/");
  return { kind: "task", path, args, program: manifest.manager };
}

export function useManifests(repository: string, active: boolean) {
  return useResource<Catalog>(repository, active, "discover_project_tools");
}

export function Manifests({ source }: { source: ReturnType<typeof useManifests> }) {
  const { catalog, error, refresh } = source;
  return (
    <>
      <div className="dev-row">
        <bdi>
          {catalog
            ? catalog.manifests.length + " project files"
            : error
              ? "Discovery failed"
              : "Finding project files…"}
        </bdi>
        <Refresh label="Refresh project files" onClick={refresh} />
      </div>
      {error && <Message error>{error}</Message>}
      {catalog?.truncated && (
        <p>Partial results. Discovery scans up to three levels of subfolders and limits large projects.</p>
      )}
      {catalog?.warnings.map((issue) => (
        <p role="alert" key={issue}>
          {issue}
        </p>
      ))}
    </>
  );
}

export function Commands({
  repository,
  children,
  refresh,
}: {
  repository: string;
  children: (request: (cmd: Command) => void, busy: boolean) => ReactNode;
  refresh?: () => void;
}) {
  const [pending, confirm] = useState<Command>();
  const job = useRunner(repository);
  const anchor = useRef<HTMLDivElement>(null);
  const complete = useRef(refresh);
  complete.current = refresh;
  useEffect(() => {
    if (pending) anchor.current?.scrollIntoView?.({ block: "nearest" });
  }, [pending]);
  useEffect(() => {
    if (["passed", "failed", "stopped", "error"].includes(job.status.state)) complete.current?.();
  }, [job.status.state]);
  return (
    <div className="dev-tools project-tools">
      <div ref={anchor}>
        {pending && (
          <Approve
            repository={repository}
            request={pending}
            cancel={() => confirm(undefined)}
            start={() => {
              confirm(undefined);
              void job.start(pending);
            }}
          />
        )}
        <Report job={job} />
      </div>
      {children(confirm, job.busy || !!pending)}
    </div>
  );
}
