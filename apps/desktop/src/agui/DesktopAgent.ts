import { NativeHistory } from "./NativeHistory.js";
import { subscribeToFrames } from "../frameBus.js";
import type { NativeAgent, NativeAgentConfig } from "./NativeAgent.js";
import type { DesktopContext } from "./types.js";

const loadAgent = () => import("./NativeAgent.js");

/**
 * Reading chats and browsing tools do not need the AG-UI client. Until the first
 * send, keep only the same replay markers NativeAgent would have collected.
 * No transcript or prompt text needs buffering while the module loads.
 */
export class DesktopAgent {
  private readonly history = new NativeHistory();
  private agent?: NativeAgent;
  private context: DesktopContext = {};
  private unsubscribe?: () => void;
  private loading?: symbol;

  constructor(private readonly config: NativeAgentConfig, private readonly load = loadAgent) {}

  observeNative() {
    if (this.agent) return this.agent.observeNative();
    this.unsubscribe ??= subscribeToFrames((frame) => {
      if (frame.kind === "disconnected") this.loading = undefined;
      if (frame.kind === "event") this.history.record(frame.session_id, frame.event);
    });
  }

  close() {
    this.loading = undefined;
    this.unsubscribe?.();
    this.unsubscribe = undefined;
    this.agent?.close();
    this.agent = undefined;
  }

  setState(context: DesktopContext) {
    this.context = context;
    this.agent?.setState(context);
  }

  changeSession(previous: string | null, current: string | null) {
    if (previous === current) return;
    this.loading = undefined;
    if (previous !== null && this.agent) {
      // Never carry a transcript, a pending run or the old thread ID into
      // another chat. The already imported module stays cached.
      this.close();
      this.observeNative();
    } else if (this.agent && current) this.agent.threadId = current;
  }

  async submitObjective(text: string): Promise<boolean> {
    if (!this.agent) {
      if (this.loading || !text.trim()) return false;
      const request = Symbol();
      const session = this.config.sessionId?.();
      this.loading = request;
      try {
        const { NativeAgent } = await this.load();
        if (this.loading !== request || session !== this.config.sessionId?.()) return false;
        this.agent = new NativeAgent({ ...this.config, threadId: session ?? this.config.threadId }, this.history);
        this.agent.setState(this.context);
        this.unsubscribe?.();
        this.unsubscribe = undefined;
        this.agent.observeNative();
      } catch (error) {
        if (this.loading !== request) return false;
        throw error;
      } finally {
        if (this.loading === request) this.loading = undefined;
      }
    }
    return this.agent.submitObjective(text);
  }
}
