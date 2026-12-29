import { useState } from "react";
import { project } from "./reviewIO.js";
import type { Command } from "./developerTools.js";
import { localConfigClient } from "../localConfig.js";
import { HOSTED_AUTO_MODEL_ID } from "../../modelPresentation.js";

interface Recipe {
  project?: { name?: string };
  agent?: { mode?: string; routing?: string };
  worktree?: { isolation?: boolean; setup?: string };
  actions?: Record<string, string[]>;
}
export function parseRecipe(value: unknown) {
  const doc = value as Recipe;
  if (
    !doc ||
    typeof doc !== "object" ||
    (doc.project?.name !== undefined && typeof doc.project.name !== "string") ||
    (doc.worktree?.setup !== undefined && typeof doc.worktree.setup !== "string") ||
    (doc.worktree?.isolation !== undefined && doc.worktree.isolation !== true) ||
    (doc.agent?.routing !== undefined && doc.agent.routing !== "auto") ||
    (doc.agent?.mode !== undefined && !["build", "plan"].includes(doc.agent.mode))
  )
    throw Error("Unsupported project settings");
  const actions = Object.entries(doc.actions ?? {});
  for (const [name, args] of actions) {
    if (
      !/^[\w.-]{1,60}$/.test(name) ||
      !Array.isArray(args) ||
      !args[0] ||
      args.some((x) => typeof x !== "string" || x.includes("\0"))
    )
      throw Error("Actions need a name and a literal argument array");
  }
  if (doc.worktree?.setup && !actions.some(([name]) => name === doc.worktree?.setup))
    throw Error("Unknown setup action");
  return { doc, actions };
}
export function RecipePanel({
  repo,
  request,
  busy,
}: {
  repo: string;
  request: (cmd: Command) => void;
  busy: boolean;
}) {
  const [data, set] = useState<ReturnType<typeof parseRecipe>>();
  const [status, report] = useState("");
  async function load() {
    set(undefined);
    report("Reading…");
    try {
      const value = await project(repo, "workspace_recipe", {});
      if (value === null) {
        report("No codypendent.toml at the project root.");
        return;
      }
      set(parseRecipe(value));
      report("");
    } catch (e) {
      report(String(e));
    }
  }
  async function defaults() {
    try {
      if (data?.doc.agent?.routing === "auto") await localConfigClient.setRunModel(HOSTED_AUTO_MODEL_ID);
      if (data?.doc.agent?.mode)
        await localConfigClient.setRunMode({ type: data.doc.agent.mode === "build" ? "Build" : "Plan" });
      window.dispatchEvent(new Event("cody-defaults-updated"));
      report("Updated local run defaults.");
    } catch (e) {
      report(String(e));
    }
  }
  return (
    <section>
      <button type="button" onClick={() => void load()}>
        Review codypendent.toml
      </button>{" "}
      {status}
      {data && (
        <>
          <strong>{data.doc.project?.name}</strong>
          {data.doc.worktree && (
            <p>Build runs use isolated worktrees. Review setup separately for this checkout.</p>
          )}
          {data.doc.agent && (
            <button type="button" onClick={() => void defaults()}>
              Apply local defaults · {data.doc.agent.mode} {data.doc.agent.routing}
            </button>
          )}
          {data.actions.map(([name, [program, ...args]]) => (
            <div key={name}>
              <code>{JSON.stringify([program, ...args])}</code>
              <button
                disabled={busy}
                type="button"
                onClick={() => request({ kind: "task", path: "", program, args })}
              >
                Review {name}
                {data.doc.worktree?.setup === name ? " · worktree setup" : ""}
              </button>
            </div>
          ))}
        </>
      )}
    </section>
  );
}
