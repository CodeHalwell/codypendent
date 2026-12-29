import { fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Database } from "../src/components/workbench/Database.js";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
beforeEach(() => {
  window.__CODY_WORKBENCH_PAGE__ = "page";
  invoke.mockReset();
});
afterEach(() => { delete window.__CODY_WORKBENCH_PAGE__; });
const click = (name: string) => fireEvent.click(screen.getByText(name));

it("runs selected SQL, sorts numeric cells, inspects a query plan and restores history without executing it", async () => {
  invoke.mockResolvedValue({ sets: [{ columns: ["score"], rows: [["10"], ["2"], [null]] }], millis: 3 });
  render(<Database active repository={null}/>);
  const area = screen.getByLabelText<HTMLTextAreaElement>("SQL");
  fireEvent.change(area, { target: { value: "SELECT 42; SELECT 13;" } });
  area.setSelectionRange(0, 10);
  click("Run selection");
  expect(invoke.mock.calls[0][1].query).toBe("SELECT 42;");
  const grid = within(await screen.findByRole("table"));
  click("score");
  expect(grid.getAllByRole("cell").map(cell => cell.textContent)).toEqual(["NULL", "2", "10"]);
  area.setSelectionRange(0, 10);
  click("Query plan");
  await screen.findByRole("table");
  expect(invoke.mock.calls[1][1].query).toBe("EXPLAIN QUERY PLAN SELECT 42;");
  fireEvent.change(screen.getByLabelText("Recent SQL"), { target: { value: "1" } });
  expect(area.value).toBe("SELECT 42;");
  expect(invoke).toHaveBeenCalledTimes(2);
});

it("previews a scoped database report, keeps the SQLite draft and drops stale outputs on engine changes", async () => {
  const result = { command: ["psql", "-c", "query"], stdout: "Tables loaded", stderr: "" };
  invoke.mockImplementation(async name => name === "workspace_file_index" ? { paths: [] } : result);
  render(<Database active repository="/demo"/>);
  await screen.findByText(/0 SQLite candidates/);
  fireEvent.change(screen.getByLabelText("SQL"), { target: { value: "SELECT 7" } });
  click("Database servers");
  click("Tables");
  await screen.findByText("Run once");
  expect(invoke.mock.calls[1][1]).toMatchObject({ confirmed: null,
    request: { engine: "server", backend: "postgres", database: "postgres", action: "tables", port: 5432 } });
  click("Run once");
  await screen.findByText("Tables loaded");
  fireEvent.change(screen.getByLabelText("Database engine"), { target: { value: "redis" } });
  expect(screen.getByLabelText("Server port")).toHaveProperty("value", "6379");
  expect(screen.queryByText("Tables loaded")).toBeNull();
  click("SQLite console");
  expect(screen.getByLabelText("SQL")).toHaveProperty("value", "SELECT 7");
});
