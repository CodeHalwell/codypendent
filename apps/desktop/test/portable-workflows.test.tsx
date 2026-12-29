import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { useState } from "react";
import { it, expect, vi } from "vitest";
import { attach, LineNote, useContextShelf } from "../src/components/ContextShelf.js";
import { classify } from "../src/components/ThreadStatus.js";
import { dispatchRemote, snapshot, validAnswers } from "../src/components/Companion.js";
import { parseRecipe } from "../src/components/workbench/Recipe.js";
import { ReviewRange, ReviewTurns } from "../src/components/workbench/ReviewRange.js";
import { scrollback } from "../src/components/workbench/TerminalHistory.js";
import { portableContext } from "../src/components/SessionActions.js";
import { initialState } from "../src/daemonState.js";
import { Composer } from "../src/components/Composer.js";

const capture = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", async original => ({
  ...await original<typeof import("@tauri-apps/api/core")>(),
  invoke: capture,
}));

it("defaults to capturing this window and keeps screen access explicit", async () => {
  const platform = vi.spyOn(navigator, "platform", "get").mockReturnValue("MacIntel");
  window.__CODY_WORKBENCH_PAGE__ = "fixture";
  const send = vi.fn();
  try {
    capture.mockResolvedValueOnce({ app: "Codypendent", title: "QA", image: "YWJj", controls: [] })
      .mockRejectedValueOnce("Screen Recording access needed");
    render(<Host send={send} />);
    fireEvent.click(screen.getByRole("button", { name: /＋ Attach/ }));
    fireEvent.click(screen.getByText("Capture in 3s"));
    await screen.findByAltText("Window preview");
    expect(capture).toHaveBeenCalledWith("window_capture", { pageKey: "fixture", labels: false, thisWindow: true });
    fireEvent.click(screen.getByLabelText("Remove Codypendent · QA"));
    fireEvent.click(screen.getByRole("button", { name: /＋ Attach/ }));
    fireEvent.change(screen.getByLabelText("Capture target"), { target: { value: "front" } });
    fireEvent.click(screen.getByText("Capture in 3s"));
    await screen.findByText("Screen Recording access needed");
    expect(capture).toHaveBeenLastCalledWith("window_capture", { pageKey: "fixture", labels: false, thisWindow: false });
    expect(screen.queryByAltText("Window preview")).toBeNull();
    expect(send).not.toHaveBeenCalled();
  } finally {
    platform.mockRestore();
    delete window.__CODY_WORKBENCH_PAGE__;
  }
});

it("previews the external window only in the originating chat and lets the user remove it", async () => {
  const platform = vi.spyOn(navigator, "platform", "get").mockReturnValue("MacIntel");
  window.__CODY_WORKBENCH_PAGE__ = "fixture";
  const send = vi.fn();
  const frame = { app: "Capture Card", title: "Window Lab", image: "YWJj", controls: [] };
  try {
    const { rerender } = render(<Host send={send} id="" />);
    fireEvent.click(screen.getByRole("button", { name: /＋ Attach/ }));
    expect(screen.getByText(/Start or open a chat/)).toBeTruthy();
    expect(screen.queryByText("Capture in 3s")).toBeNull();
    rerender(<Host send={send} id="first" />);
    fireEvent.change(screen.getByLabelText("Capture target"), { target: { value: "front" } });
    let finish!: (frame: unknown) => void;
    capture.mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
    fireEvent.click(screen.getByText("Capture in 3s"));
    expect(screen.getByText("Switch windows now…")).toBeTruthy();
    rerender(<Host send={send} id="second" />);
    await act(async () => finish(frame));
    expect(screen.queryByAltText("Window preview")).toBeNull();
    capture.mockResolvedValueOnce(frame);
    fireEvent.click(screen.getByText("Capture in 3s"));
    expect((await screen.findByAltText("Window preview")).getAttribute("src")).toBe("data:image/jpeg;base64,YWJj");
    expect(capture).toHaveBeenLastCalledWith("window_capture", { pageKey: "fixture", labels: false, thisWindow: false });
    const details = screen.getByText("Window details");
    expect(details.parentElement?.hasAttribute("open")).toBe(false);
    fireEvent.click(screen.getByLabelText("Remove Capture Card · Window Lab"));
    expect(screen.queryByAltText("Window preview")).toBeNull();
    expect(send).not.toHaveBeenCalled();
  } finally {
    platform.mockRestore();
    delete window.__CODY_WORKBENCH_PAGE__;
  }
});

function Host({ send, id = "session" }: { send: (text: string) => Promise<boolean>; id?: string }) {
  const [draft, change] = useState("Please review");
  const ctx = useContextShelf({
    repo: "root",
    id,
    draft,
    change,
    reveal: () => {},
    sessions: [],
    open: () => {},
  });
  return (
    <>
      <LineNote path="a.rs" line={12} side="after" text="a()" />
      <LineNote path="b.ts" line={4} side="before" text="b()" />
      {ctx.shelf}
      <Composer
        draft={draft}
        onDraftChange={change}
        onDraftAccepted={() => change("")}
        onSend={(text) => ctx.send(text, send)}
        isRunning={false}
      />
    </>
  );
}
it("collects multi-file comments, restores pasted content, and only clears on acceptance", async () => {
  const send = vi.fn().mockResolvedValueOnce(false).mockResolvedValueOnce(true);
  render(<Host send={send} />);
  fireEvent.click(screen.getByLabelText(/Comment on a.rs/));
  fireEvent.change(screen.getByLabelText("Review comment"), { target: { value: "Fix this guard" } });
  fireEvent.click(screen.getByLabelText(/Comment on b.ts/));
  const text = "界".repeat(11000);
  fireEvent.paste(screen.getByLabelText("Objective"), { clipboardData: { getData: () => text } });
  expect(screen.getByText(/Paste ·/)).toBeTruthy();
  fireEvent.click(screen.getByText("Stash"));
  expect(screen.queryByText(/Paste ·/)).toBeNull();
  fireEvent.click(screen.getByText(/Restore ·/));
  await act(async () => fireEvent.click(screen.getByLabelText("Send")));
  expect(send.mock.calls[0][0]).toContain("Fix this guard");
  expect(send.mock.calls[0][0]).toContain("b.ts:4 (before)");
  expect(send.mock.calls[0][0]).toContain(text);
  fireEvent.click(screen.getByLabelText(/Remove b.ts/));
  await act(async () => fireEvent.click(screen.getByLabelText("Send")));
  expect(send.mock.calls[1][0]).not.toContain("b.ts");
  expect(screen.queryByText(/Paste ·/)).toBeNull();
});
it("retains references added during an outstanding submission and isolates chats", async () => {
  let resolve!: (answer: boolean) => void;
  const result = { promise: new Promise<boolean>((r) => (resolve = r)) };
  const send = vi.fn(() => result.promise);
  const host = render(<Host send={send} />);
  act(() => attach({ kind: "Terminal", source: "output", text: "test" }));
  fireEvent.click(screen.getByLabelText("Send"));
  await waitFor(() => expect(send).toHaveBeenCalled());
  act(() => attach({ kind: "Reply", source: "latest", text: "more" }));
  await act(async () => resolve(true));
  expect(screen.getByText(/Reply · latest/)).toBeTruthy();
  expect(screen.queryByText(/Terminal · output/)).toBeNull();
  host.rerender(<Host id="other" send={send} />);
  expect(screen.queryByText(/Reply · latest/)).toBeNull();
});
it("wakes snoozed sessions on activity or timeout", () => {
  const session = { id: "1", state: "open", title: "x", updated_at: "a", created_at: "a" };
  const mark = { stamp: "a", until: 100 };
  expect(classify(session, mark, undefined, 50)).toBe("Snoozed");
  expect(classify({ ...session, updated_at: "b" }, mark, undefined, 50)).toBe("Other");
  expect(classify(session, mark, "Needs attention", 50)).toBe("Needs attention");
  expect(classify(session, mark, undefined, 101)).toBe("Other");
});
it("preserves literal task arguments and rejects shell strings", () => {
  expect(parseRecipe({ actions: { test: ["node", "x y", "$(x)"] } }).actions[0][1]).toEqual([
    "node",
    "x y",
    "$(x)",
  ]);
  expect(() => parseRecipe({ actions: { setup: "npm i" } })).toThrow();
  expect(() => parseRecipe({ worktree: { setup: "missing" } })).toThrow();
});
it("shows turn patches separately from working changes", () => {
  const item = {
    id: "p",
    type: "system" as const,
    text: "",
    timestamp: "now",
    patchFiles: ["f"],
    patchRunId: "1",
    diffPreview: "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1 +1 @@\n-a\n+b\n",
  };
  render(
    <ReviewTurns.Provider value={{ items: [item], open: vi.fn() }}>
      <ReviewRange repository="r">Working changes</ReviewRange>
    </ReviewTurns.Provider>,
  );
  fireEvent.change(screen.getByRole("combobox"), { target: { value: "Turn" } });
  expect(screen.queryByText("Working changes")).toBeNull();
  expect(screen.getByLabelText(/Comment on .*f:1 \(after/)).toBeTruthy();
});
it("keeps replayed shell history as text and joins wrapped lines", () => {
  const term = {
    buffer: {
      normal: {
        length: 3,
        getLine: (i: number) => ({
          isWrapped: i === 1,
          translateToString: () => ["echo ", "example", "done"][i],
        }),
      },
    },
  };
  expect(scrollback(term as never)).toBe("echo example\ndone");
});
it("pairs exact decisions, blocks replay, and omits hidden activity from handoffs", async () => {
  const item = {
    id: "one",
    type: "approval",
    approvalId: "a",
    approvalAction: { type: "ExecuteCommand" },
    decisionRevision: 9,
    text: "npm test",
  };
  const owner = {
    state: {
      ...initialState,
      status: "connected",
      sessionAttachmentConfirmed: true,
      activeSessionId: "s",
      isRunning: true,
      activeRunId: "r",
      transcript: [item, { type: "thought", text: "hidden" }],
    },
    busy: false,
    approve: vi.fn(),
    steer: vi.fn().mockResolvedValue({ accepted: true }),
  } as unknown as Parameters<typeof snapshot>[0];
  const frame = snapshot(owner, 0, "");
  const cmd = { revision: frame.revision, id: "one", action: "approve", decision: 9 };
  await dispatchRemote(owner, cmd, 0);
  expect(owner.approve).toHaveBeenCalledWith("a");
  await expect(dispatchRemote(owner, cmd, 1)).rejects.toThrow();
  await expect(dispatchRemote(owner, { ...cmd, decision: 8 }, 0)).rejects.toThrow();
  expect(owner.approve).toHaveBeenCalledTimes(1);
  expect(portableContext(owner.state)).not.toContain("hidden");
  expect(JSON.stringify(frame)).not.toContain("hidden");
  await dispatchRemote(owner, { ...cmd, action: "steer", text: "check types" }, 0);
  expect(owner.steer).toHaveBeenCalledWith("check types");
});
it("checks all question options and cardinality", () => {
  const item = { questionPrompts: [{ options: [{ label: "yes" }], custom: false, multiple: false }] } as never;
  expect(validAnswers(item, [["yes"]])).toBe(true);
  expect(validAnswers(item, [["no"]])).toBe(false);
  expect(validAnswers(item, [["yes", "yes"]])).toBe(false);
});

it("keeps live steering valid across token deltas while blocking another run", async () => {
  const owner = {
    state: {
      ...initialState,
      status: "connected",
      sessionAttachmentConfirmed: true,
      activeSessionId: "s",
      activeRunId: "a",
      runState: "Running",
      isRunning: true,
    },
    busy: false,
    steer: vi.fn().mockResolvedValue({ accepted: true }),
    transport: { pauseRun: vi.fn() },
    cancelRecovery: vi.fn(),
  } as unknown as Parameters<typeof snapshot>[0];
  const cmd = { revision: snapshot(owner, 0, "").revision, action: "steer", text: "stop after tests" };
  owner.state.lastSequence++;
  await dispatchRemote(owner, cmd, 0);
  await dispatchRemote(owner, { ...cmd, action: "pause" }, 0);
  expect(owner.transport?.pauseRun).toHaveBeenCalledWith("a");
  owner.state.activeRunId = "b";
  await expect(dispatchRemote(owner, cmd, 0)).rejects.toThrow();
});

it("operates the companion page with a private pairing and one-time approval", async () => {
  const { default: html } = await import("../src-tauri/src/companion/index.html?raw");
  const { default: script } = await import("../src-tauri/src/companion/app.js?raw");
  const page = new DOMParser().parseFromString(html, "text/html");
  const send = vi.fn().mockResolvedValue({
    ok: true,
    json: async () => ({
      title: "Sample",
      revision: "revision-1",
      sequence: 12,
      patchId: "p",
      diff: "+ change",
      messages: ["latest result"],
      running: true,
      status: "Running",
      decisions: [
        {
          id: "item",
          decisionRevision: 9,
          approvalId: "a",
          reviewable: true,
          approvalAction: { type: "ExecuteCommand" },
          text: "run tests",
        },
      ],
    }),
  });
  const history = { replaceState: vi.fn() };
  const setup = new Function("document", "location", "history", "fetch", "setInterval", "confirm", script);
  setup(page, { hash: "#secret", host: "127.0.0.1:4100" }, history, send, vi.fn(), () => true);
  await waitFor(() => expect(page.getElementById("title")?.textContent).toBe("Sample"));
  expect(history.replaceState).toHaveBeenCalledWith(null, "", "/");
  expect(page.getElementById("changes")?.textContent).toContain("+ change");
  expect(page.getElementById("messages")?.textContent).toContain("latest result");
  const button = Array.from(page.querySelectorAll("button")).find((b) => b.textContent === "Approve once")!;
  button.click();
  expect(send).toHaveBeenCalledTimes(2);
  const req = send.mock.calls[1][1];
  expect(req.headers.Authorization).toBe("Bearer secret");
  expect(JSON.parse(req.body)).toEqual({ action: "approve", decision: 9, id: "item", revision: "revision-1" });
});
