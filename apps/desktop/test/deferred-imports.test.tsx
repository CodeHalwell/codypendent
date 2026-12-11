import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { App } from "../src/App.js";
import type { DesktopTransport } from "../src/transport.js";
import { ContinuityTransport } from "./fixtures/ContinuityTransport.js";
import { sendObjective } from "./fixtures/sendObjective.js";

vi.mock("../src/components/ModelPicker.js", () => { throw new Error("Missing picker chunk"); });
vi.mock("../src/agui/NativeAgent.js", () => { throw new Error("Missing client chunk"); });

async function draftChat() {
  const transport = new ContinuityTransport();
  render(<App makeTransport={() => transport as unknown as DesktopTransport} />, { onCaughtError: vi.fn() });
  await screen.findByLabelText("codypendentd connected");
  fireEvent.change(screen.getByLabelText("Objective"), { target: { value: "Keep my draft" } });
  return transport;
}

it("leaves navigation and drafts usable if a secondary view cannot load", async () => {
  await draftChat();
  fireEvent.click(screen.getByTitle("Choose the model for your next run"));
  expect(await screen.findByText(/Could not load Models/)).toBeTruthy();
  fireEvent.click(screen.getByLabelText("Sessions View"));
  expect(screen.getByLabelText("Objective")).toHaveProperty("value", "Keep my draft");
});

it("keeps the unsent draft and reports a client load failure", async () => {
  const transport = await draftChat();
  await sendObjective();
  expect(screen.getByRole("alert").textContent).toContain("Could not start the workspace agent");
  expect(screen.getByLabelText("Objective")).toHaveProperty("value", "Keep my draft");
  expect(transport.starts).toEqual([]);
});
