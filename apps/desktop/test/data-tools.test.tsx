import { fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Database } from "../src/components/workbench/Database.js";
import { RestClient } from "../src/components/workbench/RestClient.js";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
beforeEach(() => {
  window.__CODY_WORKBENCH_PAGE__ = "page";
  invoke.mockReset();
});
afterEach(() => { delete window.__CODY_WORKBENCH_PAGE__; });

function edit(label: string, value: string) {
  fireEvent.change(screen.getByLabelText(label), { target: { value } });
}

it("runs scratch SQL on demand and supports filtering, NULLs and multiple result sets", async () => {
  invoke.mockResolvedValue({ sets: [
    { columns: ["name"], rows: [["Cat"], [null]] },
    { columns: ["total"], rows: [["2"]] },
  ], millis: 5, truncated: true });
  render(<Database active repository={null}/>);
  expect(invoke).not.toHaveBeenCalled();
  const query = "SELECT 'Cat' UNION SELECT NULL; SELECT 2";
  edit("SQL", query);
  fireEvent.keyDown(screen.getByLabelText("SQL"), { key: "Enter", ctrlKey: true });
  expect(invoke).toHaveBeenCalledWith("database_query", { repository: null, path: null, query, pageKey: "page" });
  expect(await screen.findByText("NULL")).toBeTruthy();
  expect(screen.getAllByRole("table")).toHaveLength(2);
  expect(screen.getByText(/Stopped at 200/)).toBeTruthy();
  fireEvent.change(screen.getAllByLabelText("Filter result rows")[0], { target: { value: "ca" } });
  expect(screen.queryByText("NULL")).toBeNull();
  expect(screen.getByText("Cat")).toBeTruthy();
});

it("opens a project schema, quotes preview identifiers and clears on checkout changes", async () => {
  invoke.mockResolvedValueOnce({ paths: ["assets/data.db", "main.ts"], skipped: 0, limited: false })
    .mockResolvedValueOnce({ sets: [{ rows: [["table", 'my"table', "CREATE TABLE…"]] }] })
    .mockResolvedValueOnce({ sets: [{ columns: ["item"], rows: [["Blue"]] }], millis: 3 });
  const { rerender } = render(<Database active repository="/repo"/>);
  expect(await screen.findByText(/1 SQLite/)).toBeTruthy();
  edit("Database path", "assets/data.db");
  fireEvent.click(screen.getByText("Open"));
  fireEvent.click(await screen.findByText('my"table'));
  expect(await screen.findByText("Blue")).toBeTruthy();
  expect(invoke).toHaveBeenLastCalledWith("database_query", {
    path: "assets/data.db", query: 'SELECT * FROM "my""table";', pageKey: "page", repository: "/repo",
  });
  rerender(<Database active repository={null}/>);
  expect(screen.queryByText("Blue")).toBeNull();
  expect(screen.queryByLabelText("Database schema")).toBeNull();
});

it("keeps request drafts local until Send and displays JSON and headers for HTTP errors", async () => {
  invoke.mockResolvedValue({
    status: 400, reason: "Bad Request", headers: [["x-id", "123"]], body: '{"id":1}', millis: 7, bytes: 8,
  });
  render(<RestClient active repository={null}/>);
  edit("Method", "POST");
  edit("Request URL", "https://example.com/submit");
  edit("Request headers", "X-Test: request-value");
  edit("Request body", "{}");
  fireEvent.click(screen.getByText("Add JSON header"));
  expect(invoke).not.toHaveBeenCalled();
  fireEvent.click(screen.getByText("Send"));
  expect(invoke).toHaveBeenCalledWith("rest_send", {
    pageKey: "page", request: { method: "POST", url: "https://example.com/submit", body: "{}",
      headers: "X-Test: request-value\nContent-Type: application/json" },
  });
  const reply = within(await screen.findByLabelText("Response"));
  expect(reply.getByText("400 Bad Request")).toBeTruthy();
  expect(reply.getByText(/"id": 1/)).toBeTruthy();
  fireEvent.click(reply.getByText("View raw"));
  expect(reply.getByText('{"id":1}')).toBeTruthy();
  fireEvent.click(reply.getByText("Headers"));
  expect(reply.getByText("x-id: 123")).toBeTruthy();
  fireEvent.click(screen.getByText("Clear all"));
  expect(screen.queryByLabelText("Response")).toBeNull();
  expect((screen.getByLabelText("Request headers") as HTMLTextAreaElement).value).toBe("");
  expect(localStorage.length).toBe(0);
});

it("drops hidden request bodies and reports transport failures", async () => {
  invoke.mockRejectedValue("Connection refused");
  render(<RestClient active repository="/repo"/>);
  edit("Method", "PATCH");
  edit("Request body", "discard");
  edit("Method", "GET");
  edit("Request URL", "http://localhost:8080");
  fireEvent.keyDown(screen.getByLabelText("Request URL"), { key: "Enter", metaKey: true });
  expect((await screen.findByRole("alert")).textContent).toBe("Connection refused");
  expect(invoke).toHaveBeenCalledWith("rest_send", { pageKey: "page",
    request: { method: "GET", url: "http://localhost:8080", headers: "", body: "" } });
});
