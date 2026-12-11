import type { SessionEvent } from "@codypendent/protocol";

/** Replay markers survive the handoff from startup to the first AG-UI run. */
export class NativeHistory {
  private readonly sequences = new Map<string | null, number>();
  private readonly runs = new Set<string>();

  baseline() { return new Map(this.sequences); }

  /** True when the incoming start belongs to an already observed run. */
  record(sessionId: string | null, event: SessionEvent) {
    this.sequences.set(sessionId, Math.max(this.sequences.get(sessionId) ?? -1, event.sequence));
    if (event.body.type !== "RunStarted") return false;
    if (this.runs.has(event.body.run_id)) return true;
    this.runs.add(event.body.run_id);
    return false;
  }
}
