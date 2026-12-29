export type TerminalRequest = { action: "read" | "run" | "interrupt"; command?: string };
export interface TerminalPrompt {
  label: string;
  command?: string;
  decide: (allow: boolean) => void;
}

interface SharedSession {
  stopped?: () => void;
  repository: string;
  text: string;
  input: { pending: boolean; revision: number };
  send: (input: string) => Promise<void>;
  prompt: (request: TerminalPrompt | null) => void;
  pending?: TerminalPrompt;
}

let current: SharedSession | undefined;

export function stopSharing(repository: string) {
  if (current?.repository !== repository) return;
  const session = current;
  current = undefined;
  session.pending?.decide(false);
  session.text = "";
  session.stopped?.();
}

export function isTerminalShared(repository: string): boolean {
  return current?.repository === repository;
}

// Sharing starts with a fresh buffer. Never copy existing xterm scrollback.
export function shareTerminal(repository: string, send: SharedSession["send"], prompt: SharedSession["prompt"],
  input = { pending: false, revision: 0 }, stopped?: () => void) {
  const session: SharedSession = { repository, send, prompt, input, text: "", stopped };
  if (current) stopSharing(current.repository);
  current = session;
  const decoder = new TextDecoder();
  return {
    cancelCommand() {
      if (session.pending?.command) session.pending.decide(false);
    },
    record(bytes: Uint8Array) {
      if (session === current) session.text = (session.text + decoder.decode(bytes, { stream: true })).slice(-12000);
    },
    revoke() {
      if (current === session) current = undefined;
      session.pending?.decide(false);
      session.text = "";
    },
  };
}

function approve(session: SharedSession, command?: string, signal?: AbortSignal) {
  if (session.pending) throw new Error("Another terminal request is awaiting confirmation.");
  return new Promise<void>((resolve, reject) => {
    const cancel = () => decide(false);
    const timer = setTimeout(cancel, 30000);
    function decide(allow: boolean) {
      if (session.pending?.decide !== decide) return;
      clearTimeout(timer);
      signal?.removeEventListener("abort", cancel);
      session.pending = undefined;
      session.prompt(null);
      if (allow && current === session) resolve();
      else reject(new Error("Terminal request declined or expired."));
    }
    session.pending = { label: command ? "Run command" : "Interrupt process", command, decide };
    signal?.addEventListener("abort", cancel, { once: true });
    session.prompt(session.pending);
  });
}

function validate(session: SharedSession, request: TerminalRequest) {
  const { action, command } = request;
  if (action === "run") {
    if (session.input.pending) throw new Error("Finish or cancel your current terminal input first.");
    if (!command?.trim() || command.length > 4096 || /[\u0000-\u001f\u007f-\u009f\u2028-\u202e\u2066-\u2069]/.test(command)) {
      throw new Error("Provide a single terminal command without control characters.");
    }
  } else if ((action !== "read" && action !== "interrupt") || command !== undefined) {
    throw new Error("Invalid terminal request.");
  }
}

async function submit(session: SharedSession, {action,command}:TerminalRequest, signal?:AbortSignal){
  const revision = session.input.revision;
  await approve(session, command, signal);
  if (current !== session || signal?.aborted) throw new Error("Terminal request cancelled.");
  if (action === "run" && revision !== session.input.revision) throw new Error("Terminal input changed.");
  await session.send(action === "interrupt" ? "\x03" : command + "\r");
  if (action === "interrupt" && revision === session.input.revision) session.input.pending = false;
}

export async function requestTerminal(repository: string, request: TerminalRequest, signal?: AbortSignal) {
  const session = current;
  if (!session || session.repository !== repository) throw new Error("Share the selected repository’s terminal first.");
  if (signal?.aborted) throw new Error("Terminal request cancelled.");
  const {action} = request;
  validate(session,request);
  if (action !== "read") await submit(session,request,signal);
  if (current !== session || signal?.aborted) throw new Error("Terminal sharing ended.");
  const output = session.text.replace(/\x1b\[[0-?]*[ -/]*[@-~]/g, "").replace(/\r\n/g, "\n");
  return { output, submitted: action !== "read" };
}
