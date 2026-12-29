import { createDocument, validateDocument } from "@codypendent/ui";
import { findNode } from "@codypendent/ui/testing";
import type { UiWorkerRuntimeOptions } from "@codypendent/ui/worker";
import { expect, it, vi } from "vitest";
import { MainView, worker } from "../src/index.js";

// Capture the real worker registration without taking over the test runner's stdio.
const registration = vi.hoisted(() => ({ options: undefined as UiWorkerRuntimeOptions | undefined }));
vi.mock(import("@codypendent/ui/worker"), async (load) => ({
  ...await load(),
  async runStdioUiWorker(options) { registration.options = options; },
}));

it("registers the panel against its rendered surface", () => {
  expect(registration.options).toMatchObject({
    pluginId: "example-remote-ui-tsx",
    surfaces: [worker],
    contributions: [{
      id: "example-agent-card", point: "panel", renderer: "MainView", documentId: worker.documentId,
    }],
  });
});

it("renders a valid document with scoped press actions", () => {
  const document = createDocument(MainView(), { documentId: worker.documentId });
  expect(validateDocument(document)).toEqual({ valid: true, issues: [] });
  for (const [id, payload] of [
    ["open-agent", { agentId: "agent-1" }],
    ["merge-pr", { prNumber: 142 }],
    ["close-pr", { prNumber: 142 }],
  ] as const) {
    expect(findNode(document.root, id)).toMatchObject({
      type: "Button",
      props: { eventHandlers: ["press"], payload },
    });
  }
});
