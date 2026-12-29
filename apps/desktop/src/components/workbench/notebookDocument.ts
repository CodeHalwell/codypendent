export interface Cell {
  id?: string;
  metadata?: unknown;
  source: string | string[];
  cell_type: "code" | "markdown" | "raw";
  execution_count?: number | null;
  outputs?: unknown[];
}

export interface Document {
  nbformat: number;
  nbformat_minor: number;
  metadata?: { language_info?: { name?: string }; kernelspec?: { language?: string } };
  cells: Cell[];
}

export interface Executed {
  index: number;
  execution_count: number;
  outputs: unknown[];
}

export function text(value: unknown): string {
  if (typeof value === "string") return value;
  return Array.isArray(value) && value.every(s => typeof s === "string") ? value.join("") : "";
}

export function validNotebook(value: string) {
  try {
    const doc: Document = JSON.parse(value);
    return doc.nbformat === 4 && Array.isArray(doc.cells) && doc.cells.every(cell =>
      ["code", "markdown", "raw"].includes(cell.cell_type)
      && (typeof cell.source === "string" || (Array.isArray(cell.source) && cell.source.every(s => typeof s === "string"))));
  } catch { return false; }
}

export function language(doc: Document) {
  const names = [doc.metadata?.language_info?.name, doc.metadata?.kernelspec?.language];
  return names.find(name => name && String(name).toLowerCase() !== "python");
}

export function code(doc: Document, end: number) {
  return doc.cells.map((cell, index) => ({ index, cell }))
    .filter(({ cell, index }) => index <= end && cell.cell_type === "code" && text(cell.source).trim());
}

export function cleared(cell: Cell): Cell {
  return cell.cell_type === "code" ? { ...cell, outputs: [], execution_count: null } : cell;
}

export function applyOutput(doc: Document, runs: Map<number, Executed>): Cell[] {
  return doc.cells.map((cell, i) => {
    const run = runs.get(i);
    return run ? { ...cell, outputs: run.outputs, execution_count: run.execution_count } : cell;
  });
}

export function notebookText(doc: Document, cells: Cell[], prior: string) {
  const indentation = prior.match(/\n([ \t]+)"/)?.[1] ?? " ";
  const result = JSON.stringify({ ...doc, cells }, null, indentation) + (prior.endsWith("\n") ? "\n" : "");
  if (new TextEncoder().encode(result).length > 512 * 1024) throw Error("Notebook too large. Clear outputs or edit the source.");
  return result;
}

export function addCell(after: number, doc: Document, type: "code" | "markdown") {
  const cells = doc.cells.slice();
  const id = doc.nbformat_minor >= 5 ? crypto.randomUUID() : undefined;
  cells.splice(after + 1, 0, cleared({ cell_type: type, source: "", metadata: {}, id }));
  return cells;
}

export function changeSource(cell: Cell, input: string) {
  const source = Array.isArray(cell.source) ? input.split(/(?<=\n)/) : input;
  return { ...cleared(cell), source };
}
