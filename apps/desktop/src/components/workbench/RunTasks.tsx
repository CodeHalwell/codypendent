import { RecipePanel } from "./Recipe.js";
import { useState } from "react";
import { Play } from "lucide-react";
import { Commands, Manifests, command, useManifests, type Manifest } from "./ProjectTools.js";
import type { Command, ToolProps } from "./developerTools.js";
import { Message } from "./workspace.js";

const programs = ["node", "python3", "uv", "npm", "pnpm", "yarn", "cargo", "make", "go", "docker"];
type Configuration = { name: string; program: string; path: string; args: string };
const blank = { name: "", program: "node", path: "", args: "" };

function appendChar(
  char: string,
  chars: Iterator<string>,
  word: string,
  quote: string,
): { word: string; quote: string } | null {
  if (char === "\\" && quote !== "'") {
    const escaped = chars.next();
    if (escaped.done) return null;
    word += escaped.value;
  } else if (char === quote) quote = "";
  else if (!quote && ['"', "'"].includes(char)) quote = char;
  else word += char;
  return { word, quote };
}

// Quotes group literal arguments. Never expand substitutions, variables or wildcards.
export function splitArguments(input: string): string[] | null {
  const args: string[] = [];
  let word: string | null = null;
  let quote = "";
  const chars = Array.from(input).values();
  for (const char of chars) {
    if (!quote && /\s/.test(char)) {
      if (word !== null) args.push(word);
      word = null;
      continue;
    }
    const next = appendChar(char, chars, word ?? "", quote);
    if (!next) return null;
    word = next.word;
    quote = next.quote;
  }
  if (quote) return null;
  if (word !== null) args.push(word);
  return args;
}

function readConfigurations(key: string) {
  try {
    const saved: Configuration[] = JSON.parse(localStorage.getItem(key) ?? "[]");
    if (
      !Array.isArray(saved) ||
      saved.some((c) => !programs.includes(c.program) || [c.name, c.args, c.path].some((v) => typeof v !== "string"))
    )
      throw Error();
    return { saved, error: "" };
  } catch {
    return { saved: [], error: "Could not read saved configurations." };
  }
}

function buildTask(manifest: Manifest, task: string): Command {
  if (["npm", "pnpm", "yarn"].includes(manifest.manager)) return command(manifest, ["run", task]);
  return command(manifest, manifest.manager === "uv" ? task.split(" ") : [task]);
}

function RunPanel({ repository, active, onOpenFile }: ToolProps & { repository: string }) {
  const source = useManifests(repository, active);
  const key = "codypendent.configurations." + repository;
  const [{ saved, error }, set] = useState(() => readConfigurations(key));
  const [draft, edit] = useState<Configuration>(blank);
  const [search, filter] = useState("");
  const args = splitArguments(draft.args);
  const name = draft.name.trim();
  const tasks = source.catalog?.manifests
    .flatMap((m) => m.tasks.map((t) => ({ manifest: m, task: t, cmd: buildTask(m, t) })))
    .filter(({ manifest, task }) => (manifest.path + " " + task).toLowerCase().includes(search.toLowerCase()));
  function persist(next: Configuration[]) {
    try {
      localStorage.setItem(key, JSON.stringify(next));
      set({ saved: next, error: "" });
    } catch {
      set({ saved, error: "Could not save configurations on this device." });
    }
  }
  return (
    <Commands repository={repository}>
      {(request, busy) => (
        <>
          <RecipePanel key={repository} repo={repository} request={request} busy={!!busy}/>
          <div className="dev-row">
            <strong>Run configuration</strong>
            <select
              aria-label="Load configuration"
              value={saved.findIndex((c) => c.name === name)}
              onChange={(e) => edit(saved[Number(e.target.value)] ?? blank)}
            >
              <option value={-1}>New configuration</option>
              {saved.map((c, index) => (
                <option key={c.name} value={index}>
                  {c.name}
                </option>
              ))}
            </select>
            <button type="button" onClick={() => edit(blank)}>
              New
            </button>
          </div>
          <div className="dev-row">
            <select
              aria-label="Program"
              value={draft.program}
              onChange={(e) => edit({ ...draft, program: e.target.value })}
            >
              {programs.map((p) => (
                <option key={p}>{p}</option>
              ))}
            </select>
            <input
              value={draft.args}
              placeholder='Arguments, e.g. "src/my app.js" --watch'
              aria-label="Arguments"
              onChange={(e) => edit({ ...draft, args: e.target.value })}
            />
            <button
              type="button"
              className="dev-primary"
              disabled={busy || !args || (!args.length && ["node", "python3"].includes(draft.program))}
              onClick={() => {
                if (args) request({ kind: "task", path: draft.path.trim(), program: draft.program, args });
              }}
            >
              <Play size={12} />
              Run
            </button>
          </div>
          {!args && <p role="alert">Close quotes and complete any trailing escape.</p>}
          <input
            aria-label="Working directory"
            value={draft.path}
            placeholder="Working directory (project root)"
            onChange={(e) => edit({ ...draft, path: e.target.value })}
          />
          <div className="dev-row">
            <input
              aria-label="Configuration name"
              value={draft.name}
              maxLength={80}
              placeholder="Name this configuration"
              onChange={(e) => edit({ ...draft, name: e.target.value })}
            />
            <button
              type="button"
              disabled={!name || !args}
              onClick={() => persist([...saved.filter((c) => c.name !== name), { ...draft, name }])}
            >
              {saved.some((c) => c.name === name) ? "Update" : "Save"}
            </button>
            {saved.some((c) => c.name === name) && (
              <button
                type="button"
                onClick={() => {
                  persist(saved.filter((c) => c.name !== name));
                  edit(blank);
                }}
              >
                Delete
              </button>
            )}
          </div>
          <p>
            Use quotes for spaces. Saved arguments stay on this device in plain text. Omit secrets. Tasks have a
            five-minute timeout.
          </p>
          {error && <p role="alert">{error}</p>}
          <h3>Build and project tasks</h3>
          <Manifests source={source} />
          <div className="dev-row">
            <input
              aria-label="Filter tasks"
              placeholder="Filter tasks by name or file"
              value={search}
              onChange={(e) => filter(e.target.value)}
            />
          </div>
          {tasks?.length === 0 && <p>No matching tasks found.</p>}
          {tasks?.map(({ manifest, task, cmd }) => (
            <div className="dev-row project-item" key={JSON.stringify([manifest.path, task])}>
              <bdi>
                <code>{task}</code>
                <br />
                <small>{manifest.path}</small>
              </bdi>
              {onOpenFile && (
                <button type="button" onClick={() => onOpenFile(manifest.path, 1)}>
                  Source
                </button>
              )}
              <button
                type="button"
                onClick={() => edit({ name: task, program: cmd.program, path: cmd.path, args: cmd.args.join(" ") })}
              >
                Configure
              </button>
              <button
                type="button"
                aria-label={"Run " + task + " in " + manifest.path}
                disabled={busy}
                onClick={() => request(cmd)}
              >
                <Play size={12} />
                Run
              </button>
            </div>
          ))}
        </>
      )}
    </Commands>
  );
}

export function RunTasks(props: ToolProps) {
  return props.repository ? (
    <RunPanel key={props.repository} {...props} repository={props.repository} />
  ) : (
    <Message>Open a project to run tasks.</Message>
  );
}
