import { act, fireEvent, screen } from "@testing-library/react";
import { vi } from "vitest";

/** Let the first send load the agent, even when the daemon reply is held. */
export async function sendObjective() {
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    await vi.dynamicImportSettled();
  });
}
