import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { ChatPopOut, useChatWindow } from "../src/components/workbench/ChatWindow.js";
import { Detached } from "../src/components/workbench/Detached.js";
import type { TranscriptItem } from "../src/types.js";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
const ask = vi.fn();
const privateName = "private-chat-fixture";
const sent: { name: string; data: any }[] = [];

class Bus {
  static open = new Set<Bus>();
  onmessage?: (event: { data: unknown }) => void;
  constructor(public name: string) { Bus.open.add(this); }
  postMessage(data: unknown) {
    sent.push({ name: this.name, data });
    for (const bus of Bus.open) {
      if (bus !== this && bus.name === this.name) bus.onmessage?.({ data });
    }
  }
  close() { Bus.open.delete(this); }
}

beforeEach(() => {
  sent.length = 0;
  vi.stubGlobal("BroadcastChannel", Bus);
  window.__CODY_CHAT_CHANNEL__ = privateName;
  localStorage.clear();
});
afterEach(() => {
  delete window.__CODY_CHAT_CHANNEL__;
  delete window.__CODY_WORKBENCH_PAGE__;
  localStorage.clear();
  vi.unstubAllGlobals();
  ask.mockReset();
  invoke.mockReset();
  sent.length = 0;
  Bus.open.clear();
});

const message = (text: string): TranscriptItem => ({ id: "item", type: "user", timestamp: "00:00", text });
function Main({ sessionId, repository = "/fixture", transcript = [message("Preview " + sessionId)] }: {
  sessionId: string | null; repository?: string | null; transcript?: TranscriptItem[];
}) {
  useChatWindow({ sessionId, repository, transcript, running: false, title: "Chat " + sessionId, ask });
  return null;
}
const field = () => screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Draft for main chat" });
const add = () => screen.getByRole<HTMLButtonElement>("button", { name: "Add to main draft" });
const type = (value: string) => fireEvent.change(field(), { target: { value } });

it("opens the native companion via the main page and shows a failed open", async () => {
  window.__CODY_WORKBENCH_PAGE__ = "main";
  invoke.mockRejectedValueOnce("Window unavailable");
  render(<ChatPopOut/>);
  fireEvent.click(screen.getByRole("button", { name: "Open Chat in separate window" }));
  expect(invoke).toHaveBeenCalledWith("detach_panel", { pageKey: "main", panel: "chat", address: null });
  expect((await screen.findByRole("alert")).textContent).toContain("Window unavailable");
});

it("mirrors the active conversation, preserves drafts by session and repository, and never submits a run", async () => {
  localStorage.setItem("codypendent.appIcon", "lilac");
  const main = render(<Main sessionId="one"/>);
  const { container } = render(<Detached panel="chat"/>);
  expect(container.querySelector("img")?.getAttribute("src")).toBe("/icons/lilac.png");
  expect(await screen.findByText("Preview one")).toBeTruthy();
  type("For one");
  main.rerender(<Main sessionId="two"/>);
  expect(screen.queryByText("Preview one")).toBeNull();
  expect(field().value).toBe("");
  type("For two");
  main.rerender(<Main sessionId="two" repository="/other"/>);
  expect(field().value).toBe("");
  main.rerender(<Main sessionId={null} transcript={[message("Not attached")]}/>);
  expect(screen.queryByText("Preview two")).toBeNull();
  expect(screen.queryByText("Not attached")).toBeNull();
  expect(field().disabled).toBe(true);
  main.rerender(<Main sessionId="one"/>);
  expect(field().value).toBe("For one");
  fireEvent.click(add());
  expect(ask).toHaveBeenCalledExactlyOnceWith("For one");
  expect(field().value).toBe("");
  expect(screen.getByText(/Added to the main draft/)).toBeTruthy();
  main.rerender(<Main sessionId="two"/>);
  expect(field().value).toBe("For two");
  main.unmount();
  expect(field().disabled).toBe(true);
  expect(screen.queryByText("Preview two")).toBeNull();
  expect(invoke).not.toHaveBeenCalled();
});

it("ignores stale and overlong requests, including requests from another checkout or channel", () => {
  const main = render(<Main sessionId="one"/>);
  const bus = new Bus(privateName);
  const draft = { type: "draft", sessionId: "one", repository: "/fixture", text: "Hello", id: 4 };
  new Bus("codypendent:studio-windows").postMessage(draft);
  bus.postMessage({ ...draft, repository: "/other" });
  bus.postMessage({ ...draft, text: " ".repeat(5) });
  bus.postMessage({ ...draft, text: "a".repeat(12_001) });
  main.rerender(<Main sessionId="two"/>);
  bus.postMessage(draft);
  main.rerender(<Main sessionId={null}/>);
  bus.postMessage({ ...draft, sessionId: null });
  expect(ask).not.toHaveBeenCalled();
});

it("publishes only bounded visible messages to a paired window and refreshes streaming text", async () => {
  delete window.__CODY_CHAT_CHANNEL__;
  const main = render(<Main sessionId="one" transcript={[message("Before pairing")]}/>);
  expect(sent).toHaveLength(0);
  main.rerender(<Main sessionId="one" transcript={[
    { ...message("not for preview"), type: "backstage", raw: ["secret context"] },
    { ...message("visible"), toolResult: "secret tool data" },
  ]}/>);
  act(() => {
    window.__CODY_CHAT_CHANNEL__ = privateName;
    window.dispatchEvent(new Event("cody-chat-ready"));
  });
  render(<Detached panel="chat"/>);
  expect(screen.getByText("visible")).toBeTruthy();
  expect(JSON.stringify(sent)).not.toMatch(/secret|not for preview|Before pairing/);
  main.rerender(<Main sessionId="one" transcript={[message("a".repeat(140_000) + "latest")]}/>);
  await waitFor(() => expect(screen.getByText(/Recent messages only/)).toBeTruthy());
  expect(document.querySelector(".transcript-user")?.textContent?.endsWith("latest")).toBe(true);
  expect(document.querySelector(".transcript-user")!.textContent!.length).toBeLessThan(97_000);
  expect(sent.every(call => call.name === privateName)).toBe(true);
});
