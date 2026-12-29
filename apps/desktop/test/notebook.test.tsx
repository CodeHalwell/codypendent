import { useState } from "react";
import { fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Notebook, validNotebook } from "../src/components/workbench/Notebook.js";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
const document = JSON.stringify({ nbformat: 4, nbformat_minor: 5, metadata: { kernelspec: { language: "python" }, custom: "keep" },
  cells: [
    { id: "a", cell_type: "markdown", source: ["**Overview**"], metadata: { tags: ["intro"] } },
    { id: "b", cell_type: "code", source: ["answer = 42\n", "answer"], execution_count: 1, metadata: {},
      outputs: [{ output_type: "display_data", data: { "text/html": "<img src='http://example.test/'>", "text/plain": "old" } }] },
    { id: "c", cell_type: "code", source: "print(answer)", outputs: [], execution_count: null, metadata: {} },
  ] });
const base = { path: "demo.ipynb", repository: "/test", value: document };
const click = (name: string) => fireEvent.click(screen.getByRole("button", { name }));
const edit = vi.fn();
const save = vi.fn();
function Draft() {
  const [value, set] = useState(document);
  return <Notebook {...base} value={value} onSave={save} onChange={next => { edit(JSON.parse(next)); set(next); }}/>;
}

beforeEach(() => {
  window.__CODY_WORKBENCH_PAGE__ = "page";
  invoke.mockReset();
  edit.mockReset();
  save.mockReset();
});
afterEach(() => { delete window.__CODY_WORKBENCH_PAGE__; });

it("renders v4 cells safely and ignores invalid source data and unsupported MIME types", () => {
  expect(validNotebook(document)).toBe(true);
  for (const value of ["not JSON", "{}", '{"nbformat":4,"cells":[null]}', '{"nbformat":4,"cells":[{"cell_type":"code","source":[42]}]}'])
    expect(validNotebook(value)).toBe(false);
  render(<Notebook {...base}/>);
  expect(screen.getByText("Overview")).toBeTruthy();
  expect(screen.getByText("old")).toBeTruthy();
  expect(screen.queryByRole("img")).toBeNull();
  expect(screen.queryByRole("textbox")).toBeNull();
  expect(invoke).not.toHaveBeenCalled();
});

it("edits, reorders, inserts and removes cells while preserving metadata and delegating save", () => {
  render(<Draft/>);
  const source = screen.getByLabelText("Source for cell 2");
  fireEvent.change(source, { target: { value: "answer = 8\nanswer" } });
  const [changed] = edit.mock.calls[0];
  expect(changed.cells[1]).toMatchObject({ source: ["answer = 8\n", "answer"], execution_count: null, outputs: [] });
  expect(changed.metadata.custom).toBe("keep");
  expect(changed.cells[0].metadata.tags).toEqual(["intro"]);
  fireEvent.keyDown(source, { key: "s", metaKey: true });
  expect(save).toHaveBeenCalledTimes(1);
  const first = () => within(screen.getByLabelText("Cell 1"));
  fireEvent.click(first().getByText("Code"));
  expect(edit.mock.calls[1][0].cells[1].id).toBeTruthy();
  fireEvent.click(first().getByRole("button", { name: "Move down" }));
  expect(edit.mock.calls[2][0].cells[1].id).toBe("a");
  fireEvent.click(first().getByRole("button", { name: "Delete cell" }));
  expect(edit).toHaveBeenCalledTimes(3);
  click("Confirm delete");
  expect(edit.mock.calls[3][0].cells).toHaveLength(3);
  expect(invoke).not.toHaveBeenCalled();
});

it("executes only reviewed cells and applies output to the draft on demand", async () => {
  const output = { index: 1, execution_count: 1, outputs: [{ output_type: "stream", name: "stdout", text: "new result" }] };
  invoke.mockResolvedValue({ failed: false, cells: [output] });
  render(<Draft/>);
  fireEvent.click(screen.getAllByText("Run through here")[0]);
  expect(invoke).not.toHaveBeenCalled();
  click("Cancel run");
  fireEvent.click(screen.getAllByText("Run through here")[0]);
  click("Run in Python");
  expect(invoke).toHaveBeenCalledWith("run_notebook", { path: base.path, repository: base.repository, pageKey: "page", document, end: 1 });
  await screen.findByText("new result");
  expect(edit).not.toHaveBeenCalled();
  click("Keep outputs in draft");
  expect(edit.mock.calls[0][0].cells[1].outputs).toEqual(output.outputs);
  expect(edit.mock.calls[0][0].cells[2].execution_count).toBeNull();
  expect(save).not.toHaveBeenCalled();
});

it("blocks execution if the draft changes during review and reports unavailable kernels", async () => {
  const panel = render(<Notebook {...base}/>);
  click("Run all");
  panel.rerender(<Notebook {...base} value={document.replace("42", "41")}/>);
  expect(screen.getByText("Run in Python")).toHaveProperty("disabled", true);
  click("Cancel run");
  invoke.mockRejectedValue("Python needs ipykernel");
  click("Run all");
  click("Run in Python");
  expect((await screen.findByRole("alert")).textContent).toContain("Python needs ipykernel");
  panel.rerender(<Notebook {...base} linked/>);
  expect(screen.queryByText("Run all")).toBeNull();
});
