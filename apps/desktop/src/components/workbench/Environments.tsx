import { useState } from "react";
import { DevelopmentContainer, ContainerReview, initialContainer } from "./DevelopmentContainer.js";
import { Resources } from "./Resources.js";
import { Commands } from "./ProjectTools.js";
import { RemoteTerminal, type Remote } from "./Terminal.js";
import type { ToolProps } from "./developerTools.js";
import { Message } from "./workspace.js";

const targetPattern = /^[a-zA-Z0-9_][a-zA-Z0-9_.-]{0,254}$/;
const dockerCommands = [
  ["Containers", "ps", "-a", "--format", "table {{.Names}}  {{.Image}}  {{.Status}}  {{.Ports}}"],
  ["Images", "image", "ls"],
  ["Build image", "build", "."],
  ["Compose up", "compose", "up", "--build", "-d"],
  ["Compose stop", "compose", "stop"],
];
const containerCommands = [
  ["Logs", "logs", "--tail", "150"],
  ["Start", "start"],
  ["Stop", "stop"],
  ["Restart", "restart"],
];

function ConfirmConnection({
  pending,
  repository,
  connect,
  cancel,
}: {
  pending: Remote;
  repository: string;
  connect: () => void;
  cancel: () => void;
}) {
  const { target } = pending;
  const port = pending.kind === "ssh" ? pending.port : undefined;
  const docker = pending.kind !== "ssh";
  return (
    <section className="dev-approve">
      <strong>Connect to a trusted {docker ? "container" : "host"}</strong>
      {pending.kind === "devcontainer" ? (
        <ContainerReview pending={pending} repository={repository} />
      ) : (
        <pre className="project-argv">
          {docker ? "docker exec -it " + target + " sh" : "ssh -t " + (port ? "-p " + port + " " : "") + "-- " + target}
        </pre>
      )}
      <div className="dev-row">
        <button type="button" onClick={cancel}>
          Cancel
        </button>
        <button
          type="button"
          className="dev-primary"
          onClick={() => {
            connect();
          }}
        >
          Connect
        </button>
      </div>
    </section>
  );
}

function Connections({ repository, active }: ToolProps & { repository: string }) {
  const [settings, update] = useState(initialContainer);
  const [kind, select] = useState<"docker" | "ssh" | "inventory" | "kubernetes">("docker");
  const [container, choose] = useState("");
  const [host, change] = useState("");
  const [port, setPort] = useState("");
  const [pending, confirm] = useState<Remote>();
  const [session, connect] = useState<Remote>();
  const docker = kind === "docker";
  const validPort = port === "" || (/^\d+$/.test(port) && Number(port) > 0 && Number(port) <= 65535);
  const valid = docker
    ? targetPattern.test(container)
    : host.split("@").length <= 2 && host.split("@").every((part) => targetPattern.test(part)) && validPort;
  if (session)
    return (
      <div className="dev-tools project-tools">
        <div className="project-connection">
          <div className="dev-row">
            <bdi>
              {session.kind.toUpperCase()} · {session.target}
            </bdi>
            <button type="button" onClick={() => connect(undefined)}>
              Disconnect
            </button>
          </div>
          <RemoteTerminal remote={session} repository={repository} active={active} />
        </div>
      </div>
    );
  return (
    <Commands repository={repository}>
      {(request, busy) => {
        function run(args: string[]) {
          request({ kind: "task", path: "", program: "docker", args });
        }
        return (
          <>
            <div className="dev-row">
              {(["docker", "inventory", "kubernetes", "ssh"] as const).map((value) => (
                <button
                  type="button"
                  key={value}
                  aria-pressed={kind === value}
                  disabled={busy || !!pending}
                  onClick={() => select(value)}
                >
                  {{ docker: "Docker", inventory: "Docker inventory", kubernetes: "Kubernetes", ssh: "SSH" }[value]}
                </button>
              ))}
            </div>
            {kind === "inventory" || kind === "kubernetes" ? (
              <Resources
                key={kind}
                engine={kind === "inventory" ? "docker" : "kubernetes"}
                active={active}
                repository={repository}
              />
            ) : (
              <>
                {docker && (
                  <>
                    <p>
                      Commands use your local Docker CLI and its configured context. Builds and Compose use the project
                      root.
                    </p>
                    <div className="dev-row">
                      {dockerCommands.map(([label, ...args]) => (
                        <button key={label} type="button" disabled={busy || !!pending} onClick={() => run(args)}>
                          {label}
                        </button>
                      ))}
                    </div>
                    <label>
                      Container name or ID
                      <input
                        value={container}
                        placeholder="web-1"
                        disabled={!!pending}
                        onChange={(e) => choose(e.target.value.trim())}
                      />
                    </label>
                    <div className="dev-row">
                      {containerCommands.map(([label, ...args]) => (
                        <button
                          key={label}
                          type="button"
                          disabled={busy || !!pending || !valid}
                          onClick={() => run([...args, container])}
                        >
                          {label}
                        </button>
                      ))}
                    </div>
                  </>
                )}
                {docker && (
                  <DevelopmentContainer
                    settings={settings}
                    update={update}
                    repository={repository}
                    disabled={busy || !!pending}
                    review={confirm}
                  />
                )}
                {!docker && (
                  <>
                    <label>
                      SSH host or alias
                      <input
                        value={host}
                        placeholder="user@host"
                        disabled={!!pending}
                        onChange={(e) => change(e.target.value.trim())}
                      />
                    </label>
                    <label>
                      Port
                      <input
                        value={port}
                        placeholder="Use SSH configuration"
                        inputMode="numeric"
                        disabled={!!pending}
                        onChange={(e) => setPort(e.target.value.trim())}
                      />
                    </label>
                    {!validPort && <p role="alert">Enter a port between 1 and 65535.</p>}
                  </>
                )}
                <p>Open a private interactive shell for remote builds and development. Editor files stay local.</p>
                {!pending ? (
                  <button
                    type="button"
                    className="dev-primary"
                    disabled={!valid || busy}
                    onClick={() =>
                      confirm(
                        kind === "docker"
                          ? { kind, target: container }
                          : { kind, target: host, ...(port ? { port: Number(port) } : {}) },
                      )
                    }
                  >
                    Open shell
                  </button>
                ) : (
                  <ConfirmConnection
                    pending={pending}
                    repository={repository}
                    cancel={() => confirm(undefined)}
                    connect={() => {
                      connect(pending);
                      confirm(undefined);
                    }}
                  />
                )}
              </>
            )}
          </>
        );
      }}
    </Commands>
  );
}

export function Environments(props: ToolProps) {
  return props.repository ? (
    <Connections key={props.repository} {...props} repository={props.repository} />
  ) : (
    <Message>Open a project to use Docker, Kubernetes or SSH.</Message>
  );
}
