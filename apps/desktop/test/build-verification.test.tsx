import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { SessionEvent } from "@codypendent/protocol";
import { Transcript } from "../src/components/Transcript.js";
import { initialState, reduce } from "../src/daemonState.js";

const note = "Build checks passed on the final changes.";
const chronicle = { id: "chronicle", media_type: "application/json", byte_length: 512, sha256: "1".repeat(64) };

function transcript(text: string, actor = "System", run = "r") {
  const events = [
    { sequence: 1, actor: { type: actor }, body: { type: "NoteAppended", text, run_id: run } },
    { sequence: 2, actor: { type: "System" }, body: { type: "RunCompleted", run_id: "r",
      disposition: { type: "Completed" }, chronicle } },
  ] as unknown as SessionEvent[];
  return reduce({ ...initialState, activeSessionId: "s" }, {
    type: "frame", frame: { kind: "history", session_id: "s", events, through: events.length },
  }).transcript;
}

describe("build checks in the transcript", () => {
  it.each([
    ["Build verification blocked. A check was declined or unavailable.", "Blocked"],
    ["Build unverified. No complete passing evidence for the final changes.", "Unverified"],
    ["Build verification failed. A check failed or timed out, or supplied tests changed.", "Failed"],
  ])("keeps %s separate from the completion disposition", (text, label) => {
    render(<Transcript connectionStatus="connected" items={transcript(text)} />);
    expect(screen.getByLabelText("Build verification").textContent).toContain("Final tree · " + label);
  });

  it("never promotes a model message or a generic completion to verified", () => {
    expect(transcript(note, "Agent").some(item => item.verification)).toBe(false);
    expect(transcript("Finished").some(item => item.verification)).toBe(false);
    expect(transcript(note, "System", "other")[0].verificationChronicle).toBeUndefined();
  });

  it("loads only the matching final-tree evidence on demand", async () => {
    const tree = "ab".repeat(32);
    const read = vi.fn(async () => new TextEncoder().encode(JSON.stringify({
      objective: "private", verification_status: "verified", verification_tree: tree,
      required_checks: ["private command"],
      actions: [{ check_request: "x", outcome: "succeeded", command_result: {
        exit_code: 0, test_passed: true, hosted_auto_candidate_tree: tree,
      }}],
      verification: [{ closed: true, result: true, start_tree: "stale", end_tree: tree }],
    })));
    render(<Transcript connectionStatus="connected" items={transcript(note)} onReadArtifact={read} />);
    expect(screen.getByLabelText("Build verification").textContent).toContain("Final tree · Verified");
    expect(read).not.toHaveBeenCalled();
    fireEvent.click(screen.getByText("Check details"));
    await screen.findByText(/1 of 2 attempts passed on this tree/);
    expect(read).toHaveBeenCalledWith(chronicle);
    expect(screen.queryByText(/private/)).toBeNull();
  });
});
