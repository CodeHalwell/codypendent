import { render, screen } from "@testing-library/react";
import { expect, it } from "vitest";
import type { ApprovalAction } from "../src/approval.js";
import { ActionReview } from "../src/components/ActionReview.js";

const url = "http://127.0.0.1:5173/project?tab=members#invite";
const inspect = (args: unknown) => ({
  type: "McpToolCall", server: "browser", tool: "browser.inspect",
  summary: "Inspect a local page", args: JSON.stringify(args),
} as const satisfies ApprovalAction);

it("shows the full destination and every requested browser step in execution order before approval", () => {
  const value = '<button>Example</button>\n' + "x".repeat(300);
  const action = inspect({ url, steps: [
    { action: "wait", selector: "#invite" },
    { action: "fill", selector: "input[name=email]", value: "user@example.com" },
    { action: "fill", selector: "#note", value },
    { action: "fill", selector: "#old", value: "" },
    { action: "click", selector: "button[type=submit]" },
    { action: "text", selector: ".confirmation" },
  ] });
  render(<ActionReview action={action} fallback="" />);
  expect(screen.getByText(url).closest("details")).toBeNull();
  expect(screen.getAllByRole("listitem").map(item => item.textContent)).toEqual([
    "Wait for #invite",
    'Fill input[name=email] with "user@example.com"',
    `Fill #note with ${JSON.stringify(value)}`,
    'Fill #old with ""',
    "Click button[type=submit]",
    "Read text from .confirmation",
  ]);
  expect(screen.queryByRole("button")).toBeNull();
  const details = screen.getByLabelText("Proposed action details");
  expect(details.closest("details")?.open).toBe(false);
  expect(JSON.parse(details.textContent!)).toEqual(action);
});

it("shows a destination without inventing actions when no steps were requested", () => {
  render(<ActionReview action={inspect({ url })} fallback="" />);
  expect(screen.getByText(url)).toBeTruthy();
  expect(screen.queryByRole("list")).toBeNull();
});

it("retains the selector and value when the browser action arrives in a wrapped agent request", () => {
  const nested = inspect({ url, steps: [{ action: "fill", selector: "#name", value: "Bryn" }] });
  const action: ApprovalAction = {
    type: "AcpToolCall", title: "Browser", agent: "test-agent", details: JSON.stringify(nested),
  };
  render(<ActionReview action={action} fallback="" />);
  expect(screen.getByText("test-agent")).toBeTruthy();
  expect(screen.getByRole("listitem").textContent).toBe('Fill #name with "Bryn"');
});

it("flags unrecognised steps and leaves unrelated connections on the generic review", () => {
  const action = inspect({ url, steps: [{ action: "unknown", selector: "#save" }] });
  const view = render(<ActionReview action={action} fallback="" />);
  expect(screen.getByRole("listitem").textContent).toContain("#save");
  view.rerender(<ActionReview action={{ ...action, server: "other" }} fallback="" />);
  expect(screen.getByText("other")).toBeTruthy();
  expect(screen.queryByText(url)).toBeNull();
});

it("shows screenshot sharing and DOM inspection before approval", () => {
  render(<ActionReview action={inspect({ url, screenshot: true, steps: [{ action: "dom", selector: "main" }] })} fallback="" />);
  expect(screen.getByText("Save the final page image and send it to the model.").closest("details")).toBeNull();
  expect(screen.getByRole("listitem").textContent).toBe("Inspect DOM at main");
});
