import { Channel, invoke } from "@tauri-apps/api/core";
import { requirePageKey } from "../pageKey.js";

export interface Position { line: number; character: number }
export interface Target extends Position { path: string; name?: string }
export interface Problem extends Position { severity: number; message: string }
export interface Completion { label: string; insertText: string; detail?: string; start?: number; end?: number }
export interface Server {
  id: string;
  name: string;
  languages: string[];
  matches: boolean;
  languageId: string | null;
  available: boolean;
  source: "system" | "bundled" | "custom" | null;
  binary: string;
  install: string;
}
export interface Catalogue { servers: Server[]; configPath: string; warning?: string }
export interface Document { path: string; value: string; truncated: boolean }
export interface TextEdit { start: Position; end: Position; newText: string }
export interface EditChoice { title: string; files: Record<string, TextEdit[]>; snapshots?: Record<string, string> }
export type EditMethod = "rename" | "format" | "fixes" | "refactor" | "fixall"
  | "rangeformat" | "organizeimports" | "addimports" | "removeimports";
export type Result = Record<EditMethod, EditChoice[]> & { preparerename: boolean; hover: string; completion: Completion[]; references: Target[]; definition: Target[]; symbols: Target[] };
export type Method = keyof Result;
type Event = { type: "diagnostics"; version: number; items: Problem[] } | { type: "error"; message: string };

export function catalogue(repository: string, path: string) {
  return invoke<Catalogue>("lsp_catalog", { pageKey: requirePageKey(), repository, path });
}

export class LanguageSession {
  private readonly key = { pageKey: requirePageKey(), id: crypto.randomUUID() };
  private version = 1;
  private closed = false;
  private pending: Promise<void> = Promise.resolve();
  constructor(private text: string) {}
  get value() { return this.text; }

  async start(repository: string, path: string, server: string, notify: (event: Event) => void) {
    const events = new Channel<Event>();
    events.onmessage = event => {
      if (this.closed || (event.type === "diagnostics" && event.version !== this.version)) return;
      notify(event);
    };
    const response = await invoke<{ capabilities: Method[] }>("lsp_open", {
      ...this.key, repository, path, server, text: this.text, version: this.version, events,
    });
    if (this.closed) this.close();
    return response.capabilities;
  }

  private async sync(value: string) {
    if (this.closed) return;
    if (this.text !== value) {
      this.text = value;
      const version = ++this.version;
      this.pending = this.pending.then(() => {
        if (!this.closed) return invoke<void>("lsp_change", { ...this.key, version, text: value });
      });
    }
    await this.pending;
  }

  async request<K extends Method>(kind: K, text: string, position: Position, newName?: string, end?: Position) {
    await this.sync(text);
    if (this.closed || this.text !== text) return;
    const version = this.version;
    const data = await invoke<Result[K]>("lsp_request", { ...this.key, version, kind, ...position, newName, end });
    if (!this.closed && this.version === version) return data;
  }

  async update(value: string, symbols: boolean) {
    await this.sync(value);
    if (symbols) return this.request("symbols", value, { line: 0, character: 0 });
  }

  close() {
    this.closed = true;
    void invoke("lsp_close", this.key).catch(() => {});
  }
}
