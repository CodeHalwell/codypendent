import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Agents } from "../src/components/workbench/Agents.js";
import type { Agent } from "../src/components/workbench/agentBatch.js";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
const props = { repository: "/repo", active: true };
const scope = { repository: "/repo", pageKey: "fixture" };

beforeEach(() => {
  invoke.mockReset();
  window.__CODY_WORKBENCH_PAGE__ = "fixture";
});
afterEach(() => { delete window.__CODY_WORKBENCH_PAGE__; });

function agent(id: string, extra: Partial<Agent> = {}): Agent {
  return {
    id, phase: "running", task: { model: id, objective: "Update " + id },
    session: "session-" + id, run: "run-" + id, activity: "Working",
    tools: 0, error: null, reply: "", questions: [], approvals: [], patch: null, ...extra,
  };
}

it("runs independent tasks, leaves hidden panes idle and scopes cancellation to the selected agent", async () => {
  let batch: Agent[] = [];
  invoke.mockImplementation(async command => {
    if (command === "list_models") return { models: [{ id: "a" }, { id: "b" }], pinned: "b" };
    if (command === "agents_start") batch = [agent("b"), agent("a")];
    return batch;
  });
  const open = vi.fn();
  const view = render(<Agents {...props} active={false} onOpenSession={open} />);
  expect(invoke).not.toHaveBeenCalled();
  view.rerender(<Agents {...props} onOpenSession={open} />);
  await screen.findAllByRole("option", { name: "a" });
  const start = screen.getByRole("button", { name: "Run 2 agents" });
  expect(start.hasAttribute("disabled")).toBe(true);
  fireEvent.change(screen.getByLabelText("Agent 1"), { target: { value: " UI " } });
  fireEvent.change(screen.getByLabelText("Agent 2"), { target: { value: "Parser" } });
  fireEvent.change(screen.getByLabelText("Agent 2 model"), { target: { value: "a" } });
  fireEvent.click(start);
  await screen.findByText("0 of 2 finished");
  expect(invoke).toHaveBeenCalledWith("agents_start", { ...scope, tasks: [
    { model: "b", objective: "UI" }, { model: "a", objective: "Parser" },
  ] });
  fireEvent.click(within(screen.getByRole("region", { name: "Agent 2" })).getByText("Session"));
  expect(open).toHaveBeenCalledWith("session-a");
  fireEvent.click(screen.getByRole("button", { name: "Stop Agent 1" }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("agents_cancel", { ...scope, id: "b" }));
  expect(invoke).not.toHaveBeenCalledWith("agents_cancel", { ...scope, id: "a" });
});

it("keeps explicit approval and question decisions on the right session", async () => {
  const a = agent("a", { approvals: [{ type: "ApprovalRequested", approval_id: "p", revision: 2,
    action: { type: "ReadFiles", paths: ["readme"] }, risk: { level: { type: "Low" }, reasons: [] } }] });
  const b = agent("b", { questions: [{ question_id: "q", revision: 4, questions: [{
    header: "Choice", question: "Which version?", multiple: false, custom: true, options: [{ label: "Stable" }],
  }] }] });
  invoke.mockResolvedValue([a, b]);
  render(<Agents {...props} />);
  const approve = await screen.findByRole("button", { name: "Approve once" });
  expect(invoke).toHaveBeenCalledTimes(1);
  fireEvent.click(approve);
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("agents_approve", { ...scope, id: "a", approvalId: "p", revision: 2, approve: true }));
  const question = within(screen.getByTestId("question-card"));
  fireEvent.click(question.getByText("Stable"));
  fireEvent.click(question.getByRole("button", { name: /submit|send|answer/i }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("agents_answer", {
    ...scope, id: "b", questionId: "q", revision: 4, outcome: { type: "Answered", answers: [["Stable"]] },
  }));
});

it("consolidates overlap without mixing patches or hiding partial failures", async () => {
  const patch = (id: string) => ({
    artifact: { id, byte_length: 60 }, files: ["demo"], additions: 1, deletions: 1,
    preview: "--- a/demo\n+++ b/demo\n@@ -1 +1 @@\n-old\n+" + id + " line\n",
    preview_truncated: id === "b",
  });
  invoke.mockResolvedValueOnce([agent("a", { patch: patch("a"), phase: "completed" }),
    agent("b", { patch: patch("b"), phase: "failed", error: "Missing tool" })])
    .mockResolvedValueOnce(patch("full").preview);
  render(<Agents {...props} />);
  await screen.findByText("2 of 2 finished");
  expect(screen.getByRole("alert").textContent).toBe("Missing tool");
  const review = within(screen.getByRole("region", { name: "Combined review" }));
  expect(review.getByText(/Multiple agents changed/)).toBeTruthy();
  expect(review.getByText("1 file")).toBeTruthy();
  expect(review.getByText("+2")).toBeTruthy();
  expect(review.getByText("a line")).toBeTruthy();
  fireEvent.click(review.getByRole("button", { name: /Agent 2/ }));
  expect(review.queryByText("a line")).toBeNull();
  fireEvent.click(review.getByRole("button", { name: "Load full patch" }));
  await review.findByText("full line");
  expect(invoke).toHaveBeenLastCalledWith("agents_patch", { ...scope, id: "b", artifactId: "b" });
});

it("rejects stale updates after switching repositories and recovers from transport failures", async () => {
  let resolve!: (batch: Agent[]) => void;
  invoke.mockReturnValueOnce(new Promise(done => { resolve = done; }))
    .mockRejectedValueOnce("Offline").mockResolvedValueOnce([agent("new", { phase: "interrupted" })]);
  const view = render(<Agents {...props} />);
  view.rerender(<Agents {...props} repository="/new" />);
  expect((await screen.findByRole("alert")).textContent).toBe("Offline");
  fireEvent.click(screen.getByRole("button", { name: "Retry" }));
  await screen.findByText("Update new");
  await act(async () => resolve([agent("old")]));
  expect(screen.queryByText("Update old")).toBeNull();
});
