import { ensureSyntaxTree, LanguageDescription } from "@codemirror/language";
import { languages } from "@codemirror/language-data";
import { EditorState } from "@codemirror/state";
import type { FileEdit, Selection } from "./refactor.js";

export const canExtract = (selection: Selection) =>
  /\.[cm]?[jt]sx?$/i.test(selection.path) && selection.from !== selection.to;

// Hoist only an entire return value or single initializer. Do not move a
// subexpression out of a condition, loop, callback or evaluation sequence.
export async function extractConstant(selection: Selection, name: string): Promise<FileEdit> {
  const { path, value, from, to } = selection;
  const language = LanguageDescription.matchFilename(languages, path);
  if (!language || !canExtract(selection)) throw Error("Select an expression in JavaScript or TypeScript.");
  if (!/^[a-zA-Z_$][\w$]*$/.test(name) || value.includes(name)) {
    throw Error("Choose an identifier that does not appear in this file.");
  }
  const syntax = await language.load();
  const parse = (doc: string) => {
    const state = EditorState.create({ doc, extensions: [syntax] });
    const tree = ensureSyntaxTree(state, doc.length, 120);
    if (!tree) throw Error("The parser could not finish. Try a smaller file.");
    tree.iterate({ enter(node) {
      if (node.type.isError) throw Error("The parser reported a syntax error. Check the file and the new name.");
    } });
    return tree;
  };
  const tree = parse(value);
  const expression = tree.resolveInner(from, 1);
  let node: typeof expression | null = expression;
  while (node && (node.from !== from || node.to !== to)) node = node.parent;
  const statement = node?.parent;
  const parent = statement?.parent?.name;
  const previous = node?.prevSibling;
  const isReturn = statement?.name === "ReturnStatement" && previous?.name === "return";
  const isInitializer = statement?.name === "VariableDeclaration" && previous?.name === "Equals"
    && previous.prevSibling?.name === "VariableDefinition" && previous.prevSibling.prevSibling?.from === statement.firstChild?.from;
  if (!statement || (parent !== "Script" && parent !== "Block") || !(isReturn || isInitializer)
    || (node?.nextSibling && node.nextSibling.name !== ";")) {
    throw Error("Select a complete return value or the right side of a single variable declaration.");
  }
  const start = value.lastIndexOf("\n", statement.from - 1) + 1;
  const indent = value.slice(start, statement.from);
  if (indent.trim()) throw Error("The statement must start on a separate line.");
  const declaration = "const " + name + " = " + value.slice(from, to) + ";\n" + indent;
  const text = value.slice(0, statement.from) + declaration + value.slice(statement.from, from) + name + value.slice(to);
  parse(text);
  return { path, expected: value, text };
}
