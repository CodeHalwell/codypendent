import { webcrypto } from "node:crypto";
import { act, fireEvent, render, renderHook, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../src/App.js";
import { Submissions } from "../src/submissions.js";
import type { DesktopTransport, Submission } from "../src/transport.js";
import { useDaemon } from "../src/useDaemon.js";
import { ContinuityTransport } from "./fixtures/ContinuityTransport.js";
import { sendObjective } from "./fixtures/sendObjective.js";

class Projects extends ContinuityTransport {
  path = "/work/A";
  mismatch = false;
  receipts: Submission[] = [];
  generation?: number;
  override async disconnect(generation?: number) {
    if (this.generation === generation) await super.disconnect();
  }
  override async connect(onFrame: Parameters<ContinuityTransport["connect"]>[0], generation?: number) {
    this.generation = generation;
    return { ...await super.connect(onFrame), repository: this.mismatch ? "/work/A" : this.path };
  }
  override async startObjective(text: string, session: string | null = null, submission?: Submission) {
    if (submission) this.receipts.push(submission);
    return super.startObjective(text, session);
  }
  currentRepository = async () => ({ path: this.path, name: this.path.slice(-1) });
  setRepository = async (path: string) => { this.path = path; return this.currentRepository(); };
  pickRepository = async () => this.setRepository("/work/B");
  client = () => this as unknown as DesktopTransport;
}

beforeEach(() => {
  vi.stubGlobal("crypto", webcrypto);
  localStorage.clear();
});
afterEach(() => {
  vi.unstubAllGlobals();
  localStorage.clear();
});

describe("project and submission identity", () => {
  it.each(["typed", "picked"])("reconnects before sending to a %s project and never resumes the previous chat", async (method) => {
    const fixture = new Projects();
    const connections = vi.spyOn(fixture, "connect");
    const attachments = vi.spyOn(fixture, "attachSession");
    render(<App makeTransport={fixture.client} />);
    await screen.findByLabelText("Repository: /work/A");
    fireEvent.change(screen.getByLabelText("Objective"), { target: { value: "Task A" } });
    await sendObjective();
    await screen.findByText("Reply to: Task A");
    fireEvent.change(screen.getByLabelText("Objective"), { target: { value: "Task B" } });
    fireEvent.click(screen.getByLabelText("Repository: /work/A"));
    if (method === "typed") {
      fireEvent.change(await screen.findByTestId("repo-path-input"), { target: { value: "/work/B" } });
      fireEvent.click(screen.getByTestId("repo-path-submit"));
    } else {
      fireEvent.click(await screen.findByTestId("repo-pick"));
    }
    await screen.findByLabelText("Repository: /work/B");
    expect(connections).toHaveBeenCalledTimes(2);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(await screen.findByLabelText("Objective")).toHaveProperty("value", "Task B");
    await sendObjective();
    await screen.findByText("Reply to: Task B");
    expect(fixture.receipts.map(entry => entry.expectedRepository)).toEqual(["/work/A", "/work/B"]);
    expect(fixture.starts[1].sessionId).toBeNull();
    expect(attachments).not.toHaveBeenCalled();
  });

  it("blocks sends across panel dismissal when the daemon returned a different repository", async () => {
    const fixture = new Projects();
    fixture.mismatch = true;
    render(<App makeTransport={fixture.client} />);
    await screen.findByLabelText("Repository: /work/A");
    fireEvent.change(screen.getByLabelText("Objective"), { target: { value: "Unsent" } });
    fireEvent.click(screen.getByLabelText("Repository: /work/A"));
    fireEvent.click(await screen.findByTestId("repo-pick"));
    await screen.findByTestId("repo-refusal");
    fireEvent.keyDown(window, { key: "Escape" });
    expect(await screen.findByLabelText("Objective")).toHaveProperty("value", "Unsent");
    expect(screen.getByRole("button", { name: "Send" })).toHaveProperty("disabled", true);
    expect(fixture.starts).toEqual([]);
  });

  it("reconciles a committed start after a lost reply and retires its submission", async () => {
    const fixture = new Projects();
    const start = fixture.startObjective.bind(fixture);
    const accepted = vi.fn();
    const receipt = vi.fn(async () => ({ session_id: "session-1", run_id: "run-1" }));
    Object.assign(fixture, { submissionReceipt: receipt });
    vi.spyOn(fixture, "startObjective").mockImplementationOnce(async (...args) => {
      await start(...args);
      throw new Error("reply lost");
    });
    const daemon = renderHook(() => useDaemon(fixture.client, undefined, { draft: "Task", accepted }));
    await waitFor(() => expect(daemon.result.current.state.status).toBe("connected"));
    await act(async () => { expect(await daemon.result.current.submit("Task")).toBe(false); });
    await act(async () => { void daemon.result.current.reconnect(); });
    await waitFor(() => expect(accepted).toHaveBeenCalledWith("Task"));
    expect(receipt).toHaveBeenCalledWith(fixture.receipts[0], false);
    expect(fixture.starts).toHaveLength(1);
    expect(daemon.result.current.state.activeSessionId).toBe("session-1");
  });

  it("retries the same submission when CreateSession succeeded but StartRun was never observed", async () => {
    const fixture = new Projects();
    const start = vi.spyOn(fixture, "startObjective").mockRejectedValueOnce(new Error("CreateSession reply lost"));
    const receipt = vi.fn(async () => null);
    Object.assign(fixture, { submissionReceipt: receipt });
    const daemon = renderHook(() => useDaemon(fixture.client));
    await waitFor(() => expect(daemon.result.current.state.status).toBe("connected"));
    await act(async () => { expect(await daemon.result.current.submit("Task")).toBe(false); });
    await act(async () => { void daemon.result.current.reconnect(); });
    await waitFor(() => expect(receipt).toHaveBeenCalled());
    await act(async () => { expect(await daemon.result.current.submit("Task")).toBe(true); });
    expect(start.mock.calls[0][2]?.submissionId).toEqual(start.mock.calls[1][2]?.submissionId);
    expect(fixture.sessions).toHaveLength(1);
  });

  it("keeps two accepted queue submissions with identical text distinct", async () => {
    const fixture = new Projects();
    const queue = vi.fn().mockResolvedValue(undefined);
    Object.assign(fixture, { queuePrompt: queue });
    const daemon = renderHook(() => useDaemon(fixture.client));
    await waitFor(() => expect(daemon.result.current.state.status).toBe("connected"));
    await act(async () => { await daemon.result.current.submit("Task"); });
    for (const _ of [1, 2]) {
      await act(async () => { expect(await daemon.result.current.queuePrompt("Again")).toBe(true); });
    }
    expect(queue).toHaveBeenCalledTimes(2);
    expect(queue.mock.calls[0][3].submissionId).not.toEqual(queue.mock.calls[1][3].submissionId);
    act(() => {
      fixture.emit("session-1", { type: "PendingPromptsChanged", prompts: [
        { id: "one", text: "Again" }, { id: "two", text: "Again" },
      ] });
    });
    expect(daemon.result.current.state.pendingPrompts.map(prompt => prompt.id)).toEqual(["one", "two"]);
  });

  it("binds queue receipts to their project, original session and submission", async () => {
    const fixture = new Projects();
    const queue = vi.fn().mockRejectedValueOnce(new Error("QueuePrompt reply lost"));
    const receipt = vi.fn(async () => ({ session_id: "session-1", run_id: null }));
    Object.assign(fixture, { submissionReceipt: receipt, queuePrompt: queue });
    const accepted = vi.fn();
    const daemon = renderHook(() => useDaemon(fixture.client, undefined, { draft: "Next", accepted }));
    await waitFor(() => expect(daemon.result.current.state.status).toBe("connected"));
    await act(async () => { expect(await daemon.result.current.submit("Task")).toBe(true); });
    await act(async () => { expect(await daemon.result.current.queuePrompt("Next")).toBe(false); });
    const submission = queue.mock.calls[0][3];
    expect(submission.expectedRepository).toBe("/work/A");
    expect(queue.mock.calls[0][4]).toEqual("session-1");
    await act(async () => { void daemon.result.current.reconnect(); });
    await waitFor(() => expect(accepted).toHaveBeenCalledWith("Next"));
    expect(receipt).toHaveBeenCalledWith(submission, true);
    expect(queue).toHaveBeenCalledTimes(1);
  });

  it.each(["Retry", "Retry with selected model"])("distinguishes %s from the other recovery action", async (label) => {
    const fixture = new Projects();
    Object.assign(fixture, { submissionDefaults: async () => ({ mode: { type: "Build" }, model: "chosen" }) });
    render(<App makeTransport={fixture.client} />);
    await screen.findByLabelText("Repository: /work/A");
    fireEvent.change(screen.getByLabelText("Objective"), { target: { value: "Task" } });
    await sendObjective();
    await screen.findByText("Reply to: Task");
    act(() => {
      fixture.emit("session-1", { type: "RunStarted", run_id: "failed", objective: "Try again", mode: { type: "Build" } });
      fixture.emit("session-1", { type: "RunCompleted", run_id: "failed", disposition: { type: "Failed", reason: "timeout" } });
    });
    fireEvent.click(await screen.findByRole("button", { name: label }));
    await waitFor(() => expect(fixture.receipts).toHaveLength(2));
    expect(fixture.receipts[1].retryRun).toBe("failed");
    expect(fixture.receipts[1].selection?.model).toBe(label === "Retry" ? undefined : "chosen");
    expect(fixture.starts[1].sessionId).toEqual("session-1");
  });

  it("keeps the same draft when a lost reply belongs to a different model", async () => {
    const fixture = new Projects();
    let model = "auto";
    const receipt = vi.fn(async () => ({ session_id: "session-1", run_id: "run-1" }));
    const accepted = vi.fn();
    Object.assign(fixture, {
      submissionDefaults: async () => ({ mode: { type: "Build" }, model }),
      submissionReceipt: receipt,
    });
    const daemon = renderHook(() => useDaemon(fixture.client, undefined, { draft: "Same", accepted }));
    await waitFor(() => expect(daemon.result.current.state.status).toBe("connected"));
    fixture.failNext = true;
    await act(async () => { expect(await daemon.result.current.submit("Same")).toBe(false); });
    model = "critique";
    await act(async () => { void daemon.result.current.reconnect(); });
    await waitFor(() => expect(daemon.result.current.state.activeSessionId).toEqual("session-1"));
    expect(accepted).not.toHaveBeenCalled();
    await act(async () => { expect(await daemon.result.current.submit("Same")).toBe(true); });
    expect(fixture.receipts.map(r => r.selection?.model)).toEqual(["auto", "critique"]);
    expect(fixture.receipts[0].submissionId).not.toEqual(fixture.receipts[1].submissionId);
  });

  it("keeps an explicit reopen ahead of a late persisted receipt", async () => {
    const fixture = new Projects();
    await new Submissions().begin("/work/A", "session-1", "Task", true);
    let resolve!: (handle: { session_id: string; run_id: null }) => void;
    const receipt = vi.fn(() => new Promise(done => { resolve = done; }));
    Object.assign(fixture, { submissionReceipt: receipt });
    const daemon = renderHook(() => useDaemon(fixture.client));
    await waitFor(() => expect(receipt).toHaveBeenCalled());
    await act(async () => { await daemon.result.current.selectSession("session-2"); });
    await act(async () => { resolve({ session_id: "session-1", run_id: null }); });
    expect(daemon.result.current.state.activeSessionId).toBe("session-2");
  });

  it("assigns distinct submissions when only the requested model or mode changed", async () => {
    const entries = new Submissions();
    const models = await Promise.all(["auto", "critique"].map(model =>
      entries.begin("/work/A", "session-1", "Same", false, undefined, { mode: { type: "Build" }, model })));
    const ask = await entries.begin("/work/A", "session-1", "Same", false, undefined, {
      mode: { type: "Ask" }, model: "auto",
    });
    expect(new Set([...models, ask].map(r => r.submissionId)).size).toEqual(3);
    const replay = await new Submissions().begin("/work/A", "session-1", "Same", false, undefined, {
      mode: { type: "Build" }, model: "auto",
    });
    expect(replay.submissionId).toBe(models[0].submissionId);
  });

  it("recovers the same pending key after reload and allocates a new one after acceptance", async () => {
    const first = await new Submissions().begin("/work/A", null, "private text", false);
    expect(localStorage.getItem(localStorage.key(0)!)).not.toContain("private text");
    const restored = new Submissions();
    const replay = await restored.begin("/work/A", null, "private text", false);
    expect(replay.submissionId).toBe(first.submissionId);
    restored.finish(replay);
    const repeat = await restored.begin("/work/A", null, "private text", false);
    expect(repeat.submissionId).not.toBe(first.submissionId);
  });
});
