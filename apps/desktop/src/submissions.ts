import type { DesktopTransport, RunHandle, Submission, SubmissionSelection } from "./transport.js";

// Only identifiers and an input fingerprint go to disk. The composer owns the draft.
// A successful receipt retires the key so intentionally repeating the text is new work.
type Pending = Submission & { sessionId: string | null; queued: boolean; digest: string; route: string; delivery?: string };
const PREFIX = "cody.submission.v1.";

async function digest(text: string): Promise<string> {
  const bytes = new TextEncoder().encode(text);
  return Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256", bytes)), b => b.toString(16).padStart(2, "0")).join("");
}

export class Submissions {
  private entries = new Map<string, Pending>();
  constructor() {
    try {
      for (let index = 0; index < localStorage.length; index++) {
        const key = localStorage.key(index);
        if (!key?.startsWith(PREFIX)) continue;
        const record = JSON.parse(localStorage.getItem(key) ?? "null") as Pending | null;
        if (record && PREFIX + record.submissionId === key) this.entries.set(record.submissionId, record);
      }
    } catch { /* In-memory receipts still survive navigation and reconnect. */ }
  }

  async begin(
    expectedRepository: string,
    sessionId: string | null,
    text: string,
    queued: boolean,
    retryRun?: string,
    selection?: SubmissionSelection,
    delivery?: string,
  ): Promise<Submission> {
    const [input, route] = await Promise.all([
      digest(text.trim()),
      digest(JSON.stringify([selection?.mode.type, selection?.model, delivery])),
    ]);
    for (const record of this.entries.values()) {
      if (record.expectedRepository === expectedRepository && record.sessionId === sessionId &&
          record.digest === input && record.queued === queued && record.retryRun === retryRun &&
          record.route === route) return { ...record, selection };
    }
    const record: Pending = {
      submissionId: crypto.randomUUID(), expectedRepository, sessionId,
      digest: input, route, queued, retryRun, delivery,
    };
    this.entries.set(record.submissionId, record);
    try { localStorage.setItem(PREFIX + record.submissionId, JSON.stringify(record)); } catch { /* memory only */ }
    return { ...record, selection };
  }

  finish(record: Submission) {
    this.entries.delete(record.submissionId);
    try { localStorage.removeItem(PREFIX + record.submissionId); } catch { /* storage unavailable */ }
  }

  async reconcile(client: DesktopTransport, repository: string, session: string | null, restoring = false): Promise<{ handle: RunHandle; record: Pending } | null> {
    if (!client.submissionReceipt) return null;
    for (const record of Array.from(this.entries.values()).reverse()) {
      if (record.expectedRepository !== repository) continue;
      if (record.sessionId !== session && !(restoring && !session)) continue;
      const handle = await client.submissionReceipt(record, record.queued);
      if (handle && (!record.sessionId || handle.session_id === record.sessionId)) return { handle, record };
    }
    return null;
  }

  async matches(record: Pending, draft: string, client: DesktopTransport) {
    if (record.retryRun || record.digest !== await digest(draft.trim())) return false;
    const selection = await client.submissionDefaults?.();
    return record.route === await digest(JSON.stringify([selection?.mode.type, selection?.model, record.delivery]));
  }
}
