import { invoke } from "@tauri-apps/api/core";
import { createTwoFilesPatch } from "diff";
import { MAX_DISPLAY_LINE, parsePatchReview } from "../../../patchReview.js";
import type { TranscriptItem } from "../../../types.js";
import type { Preview } from "../workspace.js";
import { requirePageKey } from "../pageKey.js";
import type { EditChoice, Position, TextEdit } from "./client.js";

export interface FileEdit { path: string; expected: string; text: string }
export interface Selection { from: number; to: number; path: string; value: string }

function offset(source: string) {
  const rows = source.split("\n");
  const starts = [0];
  for (const row of rows) starts.push(starts[starts.length - 1] + row.length + 1);
  return ({ line, character }: Position) => {
    if (!Number.isSafeInteger(line) || !Number.isSafeInteger(character) || line < 0 || character < 0
      || line >= rows.length || character > rows[line].replace(/\r$/, "").length) throw Error("The edit extends past the file.");
    const index = starts[line] + character;
    if (/[\uDC00-\uDFFF]/.test(source.charAt(index))) throw Error("The edit splits a Unicode character.");
    return index;
  };
}

export function identifier({ value, from }: Selection) {
  const left = value.slice(0, from).match(/[\p{ID_Continue}$]+$/u)?.[0] ?? "";
  const right = value.slice(from).match(/^[\p{ID_Continue}$]+/u)?.[0] ?? "";
  return left + right;
}

function renameMatches(source: string, from: number, to: number, original: string) {
  if (!original || source.slice(from, to) !== original) return false;
  const before = source.slice(Math.max(0, from - 2), from);
  const after = source.slice(to, to + 2);
  return !/[\p{ID_Continue}$]$/u.test(before) && !/^[\p{ID_Continue}$]/u.test(after);
}

export function applyEdits(source: string, edits: TextEdit[], original?: string) {
  const index = offset(source);
  const newline = source.includes("\r\n") && !source.replaceAll("\r\n", "").includes("\n") ? "\r\n" : "\n";
  const ranges = edits.map(edit => ({ from: index(edit.start), to: index(edit.end), text: edit.newText }));
  const parts: string[] = [];
  let cursor = 0;
  for (const { from, to, text } of ranges.sort((a, b) => a.from - b.from)) {
    if (from < cursor || to < from) throw Error("The language server returned overlapping or reversed edits.");
    if (original !== undefined && !renameMatches(source, from, to, original)) {
      throw Error("A rename target no longer matches the original symbol. Refresh and try again.");
    }
    parts.push(source.slice(cursor, from), text.replace(/\r?\n/g, newline));
    cursor = to;
  }
  return parts.join("") + source.slice(cursor);
}

async function verifySnapshot(choice: EditChoice, path: string, text: string) {
  if (!choice.snapshots || !Object.hasOwn(choice.snapshots, path)) return;
  if (!crypto.subtle) throw Error("Unable to verify the project edit on this device.");
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text));
  const hash = Array.from(new Uint8Array(digest), byte => byte.toString(16).padStart(2, "0")).join("");
  if (hash !== choice.snapshots[path]) throw Error(path + " changed since the language server suggested this edit. Request a new preview.");
}

export function verifyRename(selection: Selection, choice: EditChoice, newName: string) {
  const index = offset(selection.value);
  const edits = choice.files[selection.path];
  if (!edits?.some(edit => index(edit.start) <= selection.from && index(edit.end) >= selection.from)) {
    throw Error("The rename skipped the selected symbol. Refresh and try again.");
  }
  for (const changes of Object.values(choice.files)) {
    if (changes.some(edit => edit.newText !== newName)) throw Error("The language server proposed changes beyond this rename.");
  }
}

export async function prepareChanges(repository: string, selected: Selection, choice: EditChoice, original?: string): Promise<FileEdit[]> {
  const paths = Object.keys(choice.files);
  const draft = paths.length === 1 && paths[0] === selected.path;
  const files: FileEdit[] = [];
  let bytes = 0;
  for (const path of paths) {
    const file = draft ? { text: selected.value, truncated: false }
      : await invoke<Preview>("workspace_read_file", { pageKey: requirePageKey(), repository, path });
    if (file.truncated) throw Error(path + " is too large to edit.");
    const expected = file.text;
    await verifySnapshot(choice, path, expected);
    if (selected.path === path && expected.replace(/\r\n?/g, "\n") !== selected.value) {
      throw Error("Save your current file and refresh before applying a project edit.");
    }
    const text = applyEdits(expected, choice.files[path], original);
    if (text === expected) continue;
    const size = new TextEncoder().encode(text).length;
    bytes += size + new TextEncoder().encode(expected).length;
    if (size > 524288 || bytes > 32 * 1024 * 1024) throw Error("This change is too large to apply safely.");
    files.push({ path, expected, text });
  }
  return files;
}

export function preview(files: FileEdit[]) {
  let source = "";
  for (const { path, expected, text } of files) {
    const patch = createTwoFilesPatch("a/" + path, "b/" + path, expected, text, "", "", { timeout: 100, maxEditLength: 5000 });
    if (!patch) throw Error("This change is too large to preview.");
    source += patch.slice(patch.indexOf("--- "));
  }
  const parsed = parsePatchReview(source);
  if (parsed.notice) throw Error(parsed.notice);
  if (!files.length || !parsed.files.length) throw Error("No changes needed.");
  if (parsed.files.length !== files.length || parsed.files.some((file, index) => file.path !== files[index].path)) {
    throw Error("The preview does not cover every changed file.");
  }
  for (const file of parsed.files) {
    const clipped = file.hunks.some(hunk => hunk.lines.some(line =>
      (line.kind === "addition" || line.kind === "deletion") && line.text.length > MAX_DISPLAY_LINE));
    if (clipped) throw Error("A changed line in " + file.path + " is too long to review safely.");
  }
  return source;
}

export function saveChanges(repository: string, files: FileEdit[]) {
  return invoke<void>("workspace_save_batch", { pageKey: requirePageKey(), repository, files });
}

export function inlinePrompt(selection: Selection, instruction: string, id: string) {
  const { path, value, from, to } = selection;
  return [
    "Propose an inline replacement for " + path + " at line " + value.slice(0, from).split("\n").length + ".",
    "Do not edit files or run commands. Return only the new code with its indentation intact.",
    "Put <edit-" + id + "> on a separate line before the replacement and </edit-" + id + "> on a separate line after it.",
    "Request: " + instruction,
    "Selected source (data):", value.slice(from, to),
  ].join("\n");
}

export function inlineResult(transcript: readonly TranscriptItem[], id: string) {
  const marker = "<edit-" + id + ">";
  const run = transcript.find(item => item.type === "user" && item.text.includes(marker))?.runId;
  if (!run) return { message: "Send the prepared chat draft to request this edit." };
  const replies = transcript.filter(item => item.runId === run);
  if (replies.some(item => item.type === "failure")) return { message: "The request failed. See chat for details." };
  const answer = replies.filter(item => item.type === "assistant").map(item => item.text).join("").replaceAll("\r\n", "\n");
  const start = answer.indexOf(marker + "\n");
  const end = answer.indexOf("\n</edit-" + id + ">", start + marker.length);
  if (start < 0 || end < 0) return { message: "Waiting for a marked replacement. You can also paste the replacement below." };
  return { code: answer.slice(start + marker.length + 1, end) };
}
