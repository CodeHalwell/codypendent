import { useState } from "react";
import { Commands, Manifests, command, useManifests, type Manifest } from "./ProjectTools.js";
import type { ToolProps } from "./developerTools.js";
import { Message } from "./workspace.js";

function packageActions({ manager, yarn_classic }: Manifest) {
  const cargo = manager === "cargo",
    uv = manager === "uv";
  return {
    install: [cargo ? "fetch" : uv ? "sync" : "install"],
    add: (name: string, dev: boolean) => [
      manager === "npm" ? "install" : "add",
      ...(dev ? [manager === "npm" ? "--save-dev" : "--dev"] : []),
      name,
    ],
    remove: (name: string, dev: boolean) => [
      cargo ? "rm" : manager === "npm" ? "uninstall" : "remove",
      ...(dev && (cargo || uv) ? ["--dev"] : []),
      name,
    ],
    update: (name: string) =>
      cargo
        ? ["update", "-p", name]
        : uv
          ? ["sync", "--upgrade-package", name]
          : [manager === "yarn" ? (yarn_classic ? "upgrade" : "up") : "update", name],
  };
}

type PackageProps = { manifest: Manifest; run: (args: string[]) => void; busy: boolean };

function Install({ manifest, run, busy }: PackageProps) {
  if (manifest.path.endsWith("requirements.txt")) {
    if (manifest.venv === "missing")
      return (
        <>
          <p>Create .venv beside the requirements file, then review installation separately.</p>
          <button type="button" disabled={busy} onClick={() => run(["venv", ".venv"])}>
            Create virtual environment
          </button>
        </>
      );
    if (manifest.venv !== "ready")
      return <p role="alert">Cannot verify the local .venv. Check the directory and refresh project files.</p>;
    return (
      <button
        type="button"
        disabled={busy}
        onClick={() => run(["pip", "install", "--python", ".venv", "-r", "requirements.txt"])}
      >
        Install packages
      </button>
    );
  }
  return (
    <button type="button" disabled={busy} onClick={() => run(packageActions(manifest).install)}>
      {manifest.manager === "cargo"
        ? "Fetch packages"
        : manifest.manager === "uv"
          ? "Sync environment"
          : "Install packages"}
    </button>
  );
}

function Packages({ manifest, run, busy }: PackageProps) {
  const [query, filter] = useState("");
  const [input, set] = useState("");
  const [dev, toggle] = useState(false);
  const requirements = manifest.path.endsWith("requirements.txt");
  const actions = packageActions(manifest);
  const packages = manifest.packages.filter((p) => p.name.toLowerCase().includes(query.toLowerCase()));
  const name = input.trim();
  const valid = ["npm", "pnpm", "yarn"].includes(manifest.manager)
    ? /^(?:@[a-zA-Z0-9_][\w.-]*\/)?[a-zA-Z0-9_][\w.-]*(?:@[\w.^~-]+)?$/.test(name)
    : manifest.manager === "cargo"
      ? /^[\w][\w-]*(?:@[\w.^~-]+)?$/.test(name)
      : /^[\w][\w.-]*(?:[=~!<>]{1,2}[\w.-]+)?$/.test(name);
  return (
    <>
      <div className="dev-row">
        <bdi>
          {manifest.manager} · {manifest.packages.length} declared
        </bdi>
        <Install manifest={manifest} run={run} busy={busy} />
      </div>
      {manifest.virtual_workspace ? (
        <p>Edit workspace declarations in Cargo.toml. Select a member package to add or remove a dependency.</p>
      ) : requirements ? (
        <p>Use the editor to change individual requirements. Installation uses uv in the project environment.</p>
      ) : (
        <div className="dev-row">
          <input
            value={input}
            maxLength={180}
            placeholder="Package name"
            aria-label="Package to add"
            onChange={(e) => set(e.target.value)}
          />
          <label className="project-check">
            <input type="checkbox" checked={dev} onChange={(e) => toggle(e.target.checked)} />
            Dev
          </label>
          <button type="button" disabled={busy || !valid} onClick={() => run(actions.add(name, dev))}>
            Add package
          </button>
        </div>
      )}
      {name && !valid && <p role="alert">Enter a package name and optional version.</p>}
      <div className="dev-row">
        <input
          value={query}
          placeholder="Filter dependencies"
          aria-label="Filter dependencies"
          onChange={(e) => filter(e.target.value)}
        />
      </div>
      {!packages.length && <p>No matching declarations found.</p>}
      {packages.map((p, i) => (
        <div className="dev-row project-item" key={i}>
          <bdi>
            <code>{p.name}</code> {p.dev && <small>dev</small>} {p.workspace && <small>workspace</small>}
            <br />
            <small>{p.version}</small>
          </bdi>
          {!requirements && (
            <>
              <button type="button" disabled={busy} onClick={() => run(actions.update(p.name))}>
                Update
              </button>
              {!p.workspace && (
                <button type="button" disabled={busy} onClick={() => run(actions.remove(p.name, p.dev))}>
                  Remove
                </button>
              )}
            </>
          )}
        </div>
      ))}
    </>
  );
}

function DependencyPanel({ repository, active, onOpenFile }: ToolProps & { repository: string }) {
  const source = useManifests(repository, active);
  const [path, choose] = useState("");
  const manifests = source.catalog?.manifests.filter((m) => m.manager !== "make");
  const manifest = manifests?.find((m) => m.path === path) ?? manifests?.[0];
  return (
    <Commands repository={repository} refresh={source.refresh}>
      {(request, busy) => (
        <>
          <Manifests source={source} />
          {manifests?.length === 0 && <p>No package.json, Cargo.toml, pyproject.toml or requirements.txt found.</p>}
          {manifest && (
            <>
              <div className="dev-row">
                <select aria-label="Package manifest" value={manifest.path} onChange={(e) => choose(e.target.value)}>
                  {manifests?.map((m) => (
                    <option key={m.path}>{m.path}</option>
                  ))}
                </select>
                {onOpenFile && (
                  <button type="button" onClick={() => onOpenFile(manifest.path, 1)}>
                    Open file
                  </button>
                )}
              </div>
              <Packages
                key={manifest.path}
                manifest={manifest}
                busy={busy}
                run={(args) => request(command(manifest, args))}
              />
            </>
          )}
        </>
      )}
    </Commands>
  );
}

export function Dependencies(props: ToolProps) {
  return props.repository ? (
    <DependencyPanel key={props.repository} {...props} repository={props.repository} />
  ) : (
    <Message>Open a project to manage dependencies.</Message>
  );
}
