import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { DevContainer } from "./Terminal.js";
import type { Preview } from "./workspace.js";
import { requirePageKey } from "./pageKey.js";

const imageName = /^[a-zA-Z0-9][a-zA-Z0-9_.\-/:@]{0,254}$/;
export const initialContainer = { image: "", ports: "", readOnly: false };
type Configuration = typeof initialContainer;

function parsePorts(value: string) {
  if (!value.trim()) return [];
  const parts = value.split(",").map((s) => s.trim());
  if (parts.length > 8 || parts.some((port) => !/^\d{4,5}$/.test(port))) return null;
  const ports = parts.map(Number);
  if (ports.some((p) => p < 1024 || p > 65535) || new Set(ports).size !== ports.length) return null;
  return ports;
}

// JSON with comments is common in development container templates. Preserve strings
// verbatim and replace comments with whitespace so adjacent tokens cannot merge.
function quoted(text: string, start: number): [string, number] {
  let index = start;
  while (++index < text.length && text[index] !== '"') {
    if (text[index] === "\\") index++;
  }
  if (index >= text.length) throw new Error("Unclosed string");
  return [text.slice(start, index + 1), index + 1];
}
function tokenAt(text: string, start: number): [string, number] {
  let index = start;
  if (text[start] === '"') return quoted(text, start);
  if (text.startsWith("//", start)) {
    while (index < text.length && !/[\r\n]/.test(text[index])) index++;
    return [" ", index];
  }
  if (text.startsWith("/*", start)) {
    const end = text.indexOf("*/", start + 2);
    if (end < 0) throw new Error("Unclosed comment");
    return [" ", end + 2];
  }
  return [text[start], start + 1];
}

function configText(input: string) {
  const tokens: string[] = [];
  let previous = -1;
  for (let index = 0; index < input.length; ) {
    const [part, next] = tokenAt(input, index);
    if ((part === "]" || part === "}") && tokens[previous] === ",") tokens[previous] = " ";
    if (part.trim()) previous = tokens.length;
    tokens.push(part);
    index = next;
  }
  return tokens.join("");
}

function configuration(preview: Preview): Configuration {
  if (preview.truncated || preview.text.length > 128 * 1024) throw new Error("Choose a configuration under 128 KiB.");
  let config;
  try {
    config = JSON.parse(configText(preview.text));
  } catch {
    throw new Error("Check the JSON or comments in the selected configuration.");
  }
  if (typeof config?.image !== "string" || !imageName.test(config.image))
    throw new Error("This flow requires a literal image name. Compose and Dockerfile builds are unavailable here.");
  const ports = config.forwardPorts ?? [];
  if (!Array.isArray(ports) || !ports.every(Number.isInteger) || !parsePorts(ports.join(",")))
    throw new Error("Use up to eight distinct numeric forwardPorts from 1024 to 65535, or enter settings manually.");
  return { image: config.image, ports: ports.join(", "), readOnly: true };
}

function ImportContainer({
  repository,
  disabled,
  apply,
}: {
  repository: string;
  disabled: boolean;
  apply: (value: Configuration) => void;
}) {
  const [path, choose] = useState(".devcontainer/devcontainer.json");
  const [busy, setBusy] = useState(false);
  const [data, set] = useState<Configuration>();
  const [error, fail] = useState("");
  async function read() {
    set(undefined);
    fail("");
    setBusy(true);
    try {
      const file = await invoke<Preview>("workspace_read_file", { repository, path, pageKey: requirePageKey() });
      set(configuration(file));
    } catch (cause) {
      fail(String(cause));
    } finally {
      setBusy(false);
    }
  }
  return (
    <details className="dev-suite">
      <summary>Import devcontainer.json</summary>
      <p>
        Only the local image and numeric ports are imported. Commands, features, environment variables and extra mounts
        are ignored.
      </p>
      <div className="dev-row">
        <select
          aria-label="Container configuration"
          value={path}
          disabled={disabled || busy}
          onChange={(e) => {
            choose(e.target.value);
            set(undefined);
            fail("");
          }}
        >
          <option>.devcontainer/devcontainer.json</option>
          <option>.devcontainer.json</option>
        </select>
        <button type="button" disabled={disabled || busy} onClick={() => void read()}>
          {busy ? "Reading…" : "Read configuration"}
        </button>
      </div>
      {error && <p role="alert">{error}</p>}
      {data && (
        <div className="dev-row">
          <bdi>
            {data.image} · {data.ports ? "Ports " + data.ports : "No ports"} · Read-only checkout
          </bdi>
          <button
            type="button"
            disabled={disabled}
            onClick={() => {
              apply(data);
              set(undefined);
            }}
          >
            Use settings
          </button>
        </div>
      )}
    </details>
  );
}

export function DevelopmentContainer({
  repository,
  settings,
  update,
  disabled,
  review,
}: {
  repository: string;
  settings: Configuration;
  update: (value: Configuration) => void;
  disabled: boolean;
  review: (request: DevContainer) => void;
}) {
  const ports = parsePorts(settings.ports);
  return (
    <>
      <h3>Development container</h3>
      <p>Run a temporary shell with the project mounted at /workspace. Select a local Docker context first.</p>
      <ImportContainer repository={repository} disabled={disabled} apply={update} />
      <div className="dev-row">
        <input
          value={settings.image}
          aria-label="Local image"
          placeholder="Local image, e.g. node:22"
          disabled={disabled}
          onChange={(e) => update({ ...settings, image: e.target.value.trim() })}
        />
        <input
          value={settings.ports}
          aria-label="Container ports"
          placeholder="Optional ports, e.g. 3000, 8080"
          disabled={disabled}
          onChange={(e) => update({ ...settings, ports: e.target.value })}
        />
      </div>
      {!ports && <p role="alert">Enter up to eight distinct ports from 1024 to 65535, separated by commas.</p>}
      <div className="dev-row">
        <label>
          <input
            type="checkbox"
            checked={settings.readOnly}
            disabled={disabled}
            onChange={(e) => update({ ...settings, readOnly: e.target.checked })}
          />{" "}
          Read-only checkout
        </label>
        <button
          type="button"
          disabled={disabled || !ports || !imageName.test(settings.image)}
          onClick={() =>
            review({ kind: "devcontainer", target: settings.image, readOnly: settings.readOnly, ports: ports ?? [] })
          }
        >
          Mount project
        </button>
      </div>
    </>
  );
}

export function ContainerReview({ pending, repository }: { pending: DevContainer; repository: string }) {
  const mount = "type=bind,src=" + repository + ",dst=/workspace" + (pending.readOnly ? ",readonly" : "");
  const ports = (pending.ports ?? []).map((port) => " --publish 127.0.0.1:" + port + ":" + port).join("");
  return (
    <>
      <p>
        {pending.readOnly
          ? "The image can read your whole checkout, including hidden files. The project mount is read-only."
          : "The image can read and write your whole checkout, including hidden files. Changes persist after you exit."}
      </p>
      {ports && <p>Ports bind to the Docker host’s loopback interface while the container runs.</p>}
      <pre className="project-argv">
        {"docker run --pull=never --rm -it --mount " +
          JSON.stringify(mount) +
          ports +
          " -w /workspace --entrypoint sh " +
          pending.target}
      </pre>
    </>
  );
}
