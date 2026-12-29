import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import type { SessionEvent } from "@codypendent/protocol";
import { App } from "../src/App.js";
import type { DesktopTransport } from "../src/transport.js";
import { initialState, reduce } from "../src/daemonState.js";
import { completedReply } from "../src/planHandoff.js";
import { ContinuityTransport } from "./fixtures/ContinuityTransport.js";

const sessionId = "implementation";
const model = "acp/claude-acp#sonnet";
const agent = { type: "Agent", agent_id: "coder", run_id: "run", model } as const;

function history() {
  return [
    { type: "RunStarted", run_id: "run", objective: "Fix the parser", mode: { type: "Build" } },
    { type: "ModelStreamDelta", run_id: "run", text: "Tests pass." },
    { type: "RunCompleted", run_id: "run", disposition: { type: "Completed", summary: "Tests pass." } },
  ].map((body, i) => ({ sequence: i + 1, occurred_at: "", actor: i ? agent : { type: "System" }, body }) as SessionEvent);
}

afterEach(() => localStorage.removeItem("codypendent.desktop.layout"));

it.each([
  ["workbench", "Helpful", "feedback: good"],
  ["classic", "Not helpful", "feedback: bad"],
])("rates the recorded ACP response in %s without sending or clearing the draft", async (layout, label, objective) => {
  localStorage.setItem("codypendent.desktop.layout", layout);
  const transport = Object.assign(new ContinuityTransport(), {
    currentRepository: async () => ({ path: "/fixture/repo", name: "repo", branch: "main" }),
  });
  transport.sessions.push({ session_id: sessionId, title: "Parser", state: "open", created_at: "", updated_at: "" });
  transport.histories.set(sessionId, history());
  render(<App makeTransport={() => transport as unknown as DesktopTransport} />);
  await screen.findByRole("textbox");
  const sidebar = screen.queryByRole("button", { name: "Show sidebar" });
  if (sidebar) fireEvent.click(sidebar);
  fireEvent.click(await screen.findByRole("button", { name: "Session Parser" }));
  const button = await screen.findByRole("button", { name: label });
  const draft = screen.getByRole("textbox") as HTMLTextAreaElement;
  fireEvent.change(draft, { target: { value: "A separate idea" } });
  expect(transport.starts).toEqual([]);
  await act(async () => fireEvent.click(button));
  expect(transport.starts).toEqual([{ objective, sessionId }]);
  expect(draft.value).toBe("A separate idea");
  expect(screen.queryByRole("group", { name: "Rate this response locally" })).toBeNull();
});

it("only offers feedback for the last successful reply by the same recorded ACP agent", () => {
  const state = reduce(initialState, { type: "frame", frame: { kind: "history", session_id: sessionId, through: 3, events: history() } });
  const ready = { ...state, status: "connected" as const, sessionAttachmentConfirmed: true };
  expect(completedReply(ready)?.feedbackItemId).toBe(ready.transcript.at(-1)?.id);
  for (const change of [
    { sessionAttachmentConfirmed: false }, { attachingSessionId: "another" }, { isRunning: true },
    { transcript: [] }, { durableEvents: history().slice(0, 2) },
    { transcript: ready.transcript.map(item => ({ ...item, modelId: "acp/other" })) },
    { transcript: ready.transcript.map(item => ({ ...item, text: " " })) },
    { durableEvents: history().map(event => ({ ...event, actor: { ...agent, model: "openai/example" } })),
      transcript: ready.transcript.map(item => ({ ...item, modelId: "openai/example" })) },
    { durableEvents: [...history(), { ...history()[2], sequence: 4, actor: { type: "System" } as const }] },
  ]) expect(completedReply({ ...ready, ...change })?.feedbackItemId).toBeUndefined();
});
