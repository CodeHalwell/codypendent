import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { ApprovalModePicker } from "../src/components/ApprovalModePicker.js";
import { Composer } from "../src/components/Composer.js";
import type { ApprovalSettings } from "../src/components/localConfig.js";

const auto: ApprovalSettings = { mode: "auto", reviewer_model: null };
const ask: ApprovalSettings = { mode: "ask", reviewer_model: null };
function fixture() {
  return { approvalSettings: vi.fn().mockResolvedValue(auto), setApprovalMode: vi.fn().mockResolvedValue(undefined) };
}
function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>(done => { resolve = done; });
  return { promise, resolve };
}

it("reads the effective mode and changes it without changing the draft", async () => {
  const client = fixture();
  render(<Composer draft="Keep this draft" isRunning={false} onSend={vi.fn()}
    approvalPicker={<ApprovalModePicker client={client} />} />);
  const picker = await screen.findByRole("combobox", { name: "Tool approvals" });
  await waitFor(() => expect(picker).toHaveProperty("value", "auto"));
  client.approvalSettings.mockResolvedValue(ask);
  fireEvent.change(picker, { target: { value: "ask" } });
  await waitFor(() => expect(picker).toHaveProperty("value", "ask"));
  expect(client.setApprovalMode).toHaveBeenCalledWith("ask");
  expect(screen.getByRole("textbox", { name: "Objective" })).toHaveProperty("value", "Keep this draft");
});

it("never invents a mode after failed reads and supports retry", async () => {
  const client = fixture(); client.approvalSettings.mockRejectedValueOnce(new Error("Unreadable policy"));
  render(<ApprovalModePicker client={client} />);
  expect((await screen.findByRole("status")).textContent).toContain("Approval settings unavailable");
  const picker = screen.getByRole("combobox");
  expect(picker).toHaveProperty("disabled", true);
  expect(picker).toHaveProperty("value", "");
  fireEvent.click(screen.getByRole("button", { name: "Retry approval settings" }));
  await waitFor(() => expect(picker).toHaveProperty("value", "auto"));
  expect(picker).toHaveProperty("disabled", false);
});

it("shows the authoritative workspace restriction after saving", async () => {
  const client = fixture(); client.approvalSettings.mockResolvedValue(ask);
  render(<ApprovalModePicker client={client} />);
  const picker = screen.getByRole("combobox");
  await waitFor(() => expect(picker).toHaveProperty("disabled", false));
  fireEvent.change(picker, { target: { value: "auto" } });
  expect((await screen.findByRole("status")).textContent).toContain("workspace requires manual approval");
  expect(picker).toHaveProperty("value", "ask");
});

it("keeps the previous mode visible with the error when a save fails", async () => {
  const client = fixture(); client.setApprovalMode.mockRejectedValueOnce(new Error("Disk full"));
  render(<ApprovalModePicker client={client} />);
  const picker = screen.getByRole("combobox");
  await waitFor(() => expect(picker).toHaveProperty("disabled", false));
  const previous = (picker as HTMLSelectElement).value;
  fireEvent.change(picker, { target: { value: "ask" } });
  const status = await screen.findByRole("status");
  expect(status.textContent).toContain("Disk full");
  // The save did not happen, so the previously-effective mode stays shown —
  // wiping it to "unavailable" would misreport a settings read failure as a
  // save failure.
  expect(picker).toHaveProperty("value", previous);
  expect(picker).toHaveProperty("disabled", false);
});

it("ignores late reads from a previously selected repository", async () => {
  const old = deferred<ApprovalSettings>(); const client = fixture();
  client.approvalSettings.mockReturnValueOnce(old.promise).mockResolvedValue(ask);
  const view = render(<ApprovalModePicker client={client} repository="/old" />);
  view.rerender(<ApprovalModePicker client={client} repository="/new" />);
  await waitFor(() => expect(screen.getByRole("combobox")).toHaveProperty("value", "ask"));
  await act(async () => old.resolve(auto));
  expect(screen.getByRole("combobox")).toHaveProperty("value", "ask");
});

it("reads policy for the attached chat and ignores a retired chat read", async () => {
  const old = deferred<ApprovalSettings>(); const client = fixture();
  client.approvalSettings.mockReturnValueOnce(old.promise).mockResolvedValue(ask);
  const view = render(<ApprovalModePicker client={client} sessionId="old-chat" />);
  view.rerender(<ApprovalModePicker client={client} sessionId="new-chat" />);
  await waitFor(() => expect(screen.getByRole("combobox")).toHaveProperty("value", "ask"));
  expect(client.approvalSettings.mock.calls).toEqual([["old-chat"], ["new-chat"]]);
  await act(async () => old.resolve(auto));
  expect(screen.getByRole("combobox")).toHaveProperty("value", "ask");
});

it("refreshes the current repository after a global save finishes", async () => {
  const saved = deferred<void>(); const client = fixture();
  client.setApprovalMode.mockReturnValueOnce(saved.promise);
  const view = render(<ApprovalModePicker client={client} repository="/old" />);
  const picker = screen.getByRole("combobox");
  await waitFor(() => expect(picker).toHaveProperty("disabled", false));
  fireEvent.change(picker, { target: { value: "ask" } });
  client.approvalSettings.mockResolvedValue(ask);
  view.rerender(<ApprovalModePicker client={client} repository="/new" />);
  await waitFor(() => expect(picker).toHaveProperty("value", "ask"));
  expect(picker).toHaveProperty("disabled", true);
  client.approvalSettings.mockResolvedValue(auto);
  await act(async () => saved.resolve());
  expect(picker).toHaveProperty("value", "auto");
  expect(picker).toHaveProperty("disabled", false);
});

it("refreshes a remounted picker when the previous picker finishes saving", async () => {
  const saved = deferred<void>(); const client = fixture();
  client.setApprovalMode.mockReturnValueOnce(saved.promise);
  const old = render(<ApprovalModePicker client={client} />);
  await waitFor(() => expect(screen.getByRole("combobox")).toHaveProperty("disabled", false));
  fireEvent.change(screen.getByRole("combobox"), { target: { value: "ask" } });
  old.unmount();
  render(<ApprovalModePicker client={client} />);
  await waitFor(() => expect(screen.getByRole("combobox")).toHaveProperty("value", "auto"));
  client.approvalSettings.mockResolvedValue(ask);
  await act(async () => saved.resolve());
  expect(screen.getByRole("combobox")).toHaveProperty("value", "ask");
});
