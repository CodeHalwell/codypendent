import { fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { RestClient } from "../src/components/workbench/RestClient.js";
import { blank, openApiOperations, resolveRequest, saveable } from "../src/components/workbench/apiRequests.js";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
beforeEach(() => {
  localStorage.clear();
  window.__CODY_WORKBENCH_PAGE__ = "page";
  invoke.mockReset().mockResolvedValue({ status: 200, reason: "OK", headers: [], body: "{}", millis: 1, bytes: 2 });
});
afterEach(() => { localStorage.clear(); delete window.__CODY_WORKBENCH_PAGE__; });
const edit = (label: string, value: string) => fireEvent.change(screen.getByLabelText(label), { target: { value } });
const click = (name: string) => fireEvent.click(screen.getByText(name));
const renderClient = () => render(<RestClient active repository="/project"/>);

it("loads an OpenAPI operation offline and requires explicit environment values", async () => {
  renderClient();
  click("OpenAPI 3");
  edit("OpenAPI document", JSON.stringify({
    openapi: "3.1.0", servers: [{ url: "https://untrusted.example" }],
    paths: { "/books/{id}": { parameters: [{ in: "query", name: "q", required: true }], get: { summary: "Fetch title" } } },
  }));
  click("Read operations");
  edit("OpenAPI operation", "0");
  expect(screen.getByLabelText("Request URL")).toHaveProperty("value", "{{BASE_URL}}/books/{{id}}?q={{q}}");
  click("Send");
  expect(screen.getByRole("alert").textContent).toContain("Missing environment variable BASE_URL");
  expect(invoke).not.toHaveBeenCalled();
  click("Environment · Default");
  edit("Environment variables", "BASE_URL=http://localhost:3456\nid=1/2\nq=x&y");
  click("Send");
  await screen.findByText("200 OK");
  expect(invoke).toHaveBeenCalledWith("rest_send", { pageKey: "page", request: {
    method: "GET", url: "http://localhost:3456/books/1%2F2?q=x%26y", body: "", headers: "",
  } });
  expect(localStorage.length).toBe(0);
});

it("validates GraphQL variables and uses a POST envelope before rendering responses", async () => {
  renderClient();
  click("GraphQL");
  edit("Request URL", "http://localhost:3456/graphql");
  const query = "query User($n: Int!) { user(id: $n) { name } }";
  edit("GraphQL operation", query);
  edit("GraphQL variables", "[]");
  click("Send");
  expect(screen.getByRole("alert").textContent).toContain("JSON object");
  expect(invoke).not.toHaveBeenCalled();
  edit("GraphQL variables", '{"n":42}');
  click("Send");
  await screen.findByText("200 OK");
  expect(invoke.mock.calls[0][1].request).toEqual({
    method: "POST", url: "http://localhost:3456/graphql",
    headers: "Content-Type: application/json", body: JSON.stringify({ query, variables: { n: 42 } }),
  });
  edit("GraphQL variables", '{"n":43}');
  expect(screen.getByText(/Previous response/)).toBeTruthy();
});

it("persists reviewed templates only, never environment values or hidden request bodies", async () => {
  const app = renderClient();
  click("Environment · Default");
  edit("New environment name", "Staging");
  click("Add environment");
  edit("Environment variables", "TOKEN=mock-only\nid=42");
  edit("Method", "POST");
  edit("Request URL", "http://localhost:4321/items/{{id}}");
  edit("Request headers", "Authorization: Bearer {{TOKEN}}");
  edit("Request body", "form draft");
  click("Collections · 0");
  edit("Request name", "Item");
  click("Review save");
  expect(localStorage.length).toBe(0);
  const review = within(screen.getByLabelText("Review saved template"));
  fireEvent.click(review.getByText("Save request"));
  expect(JSON.stringify(localStorage)).not.toMatch(/mock-only|form draft|Staging/);
  click("Send");
  await screen.findByText("200 OK");
  expect(invoke.mock.calls[0][1].request.headers).toBe("Authorization: Bearer mock-only");
  app.rerender(<RestClient active repository="/other"/>);
  expect(screen.queryByText("Item")).toBeNull();
  app.rerender(<RestClient active repository="/project"/>);
  click("Collections · 1");
  click("Item");
  expect(screen.getByLabelText("Request body")).toHaveProperty("value", "");
  expect(screen.getByLabelText("Environment variables")).toHaveProperty("value", "");
  click("Send");
  expect(screen.getByRole("alert").textContent).toContain("Missing environment");
  fireEvent.click(screen.getByLabelText("Remove Item"));
  click("Confirm removal");
  expect(screen.queryByText("Item")).toBeNull();
});

it("rejects pasted credentials, raw query values, invalid specifications and duplicate environment keys", () => {
  for (const request of [
    { ...blank, url: "https://test:pass@example.test" },
    { ...blank, url: "https://example.test?token=private" },
    { ...blank, url: "https://example.test", headers: "X-Special: avoid saving" },
    { ...blank, url: "https://example.test", headers: "Authorization: Bearer private" },
  ]) expect(() => saveable({ name: "a", group: "b", request }, false)).toThrow();
  expect(() => resolveRequest(blank, "A=1\nA=2")).toThrow();
  expect(() => openApiOperations('{"swagger":"2.0"}')).toThrow();
  expect(() => openApiOperations('{"openapi":"3.1.0","paths":{"//x":{"get":{}}}}')).toThrow();
});
