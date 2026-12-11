import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { SessionSearchResult } from "@codypendent/protocol";
import { App } from "../src/App.js";
import { SessionLibrary } from "../src/components/SessionLibrary.js";
import type { DesktopTransport, SessionSearchAnswer } from "../src/transport.js";
import { ContinuityTransport } from "./fixtures/ContinuityTransport.js";

afterEach(() => vi.useRealTimers());

function hit(id: string, title: string, excerpt?: string): SessionSearchResult {
  return {
    session: { session_id: id, title, state: "open", created_at: "2026-09-08", updated_at: "2026-09-08" },
    deep_link: { type: "Session", session_id: id }, scope: { type: "Session" }, score: 1,
    source: { type: excerpt ? "Transcript" : "Title" }, excerpt, stable_identity: id + (excerpt ?? "title"),
  };
}

describe("chat search", () => {
  it.each([false, true])("uses the latest chat state across pages (repeated source: %s)", async (repeat) => {
    vi.useFakeTimers();
    const first = hit("a", "Initial title");
    const other = hit("b", "Other chat");
    const excerpt = hit("a", first.session.title, "Earlier match");
    const updated = hit("a", "Renamed chat", repeat ? "Earlier match" : "Later match");
    updated.session = { ...updated.session, state: "closed", pinned: true, archived_at: "2026-09-10" };
    const searchSessions = vi.fn(async (query: string, cursor: string | null): Promise<SessionSearchAnswer> => ({
      query, cursor, page: cursor === null ? { items: [first, other, excerpt], next_cursor: "next" }
        : { items: [updated] },
    }));
    const onOpenSession = vi.fn();
    render(<SessionLibrary transport={{ searchSessions } as unknown as DesktopTransport} onOpenSession={onOpenSession} />);
    await act(async () => vi.advanceTimersByTime(200));
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Load the next page" })));
    const rows = screen.getAllByRole("group", { name: /\S/ });
    expect(rows.map((row) => row.getAttribute("aria-label"))).toEqual(["Renamed chat", "Other chat"]);
    const row = within(rows[0]);
    const open = row.getByRole("button", { name: "Open Renamed chat" }) as HTMLButtonElement;
    expect(open.disabled).toBe(true);
    expect(row.getByRole("button", { name: "Unpin" })).toBeTruthy();
    expect(row.getByRole("button", { name: "Restore" })).toBeTruthy();
    expect(row.getAllByText("Earlier match")).toHaveLength(1);
  });

  it("groups matches across pages without duplicating actions or losing rank", async () => {
    vi.useFakeTimers();
    const first = hit("a", "Index [src] files");
    const other = hit("b", "Skip [src] files");
    const excerpt = hit("a", first.session.title, "Look in [SRC] for files");
    const searchSessions = vi.fn(async (query: string, cursor: string | null): Promise<SessionSearchAnswer> => ({
      query, cursor, page: cursor === null ? { items: [first, other, excerpt], next_cursor: "next" }
        : { items: [excerpt, hit("a", first.session.title, "Review files in [src]")] },
    }));
    const onOpenSession = vi.fn();
    const client = Object.assign(new ContinuityTransport(), { searchSessions });
    render(<SessionLibrary transport={client as unknown as DesktopTransport} onOpenSession={onOpenSession} />);
    fireEvent.change(screen.getByLabelText("Search sessions"), { target: { value: "[src] files" } });
    await act(async () => vi.advanceTimersByTime(200));
    expect(screen.getByTestId("library-count").textContent).toBe("3 matches in 2 chats loaded · more available");
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Load the next page" })));
    expect(searchSessions).toHaveBeenLastCalledWith("[src] files", "next");
    expect(screen.getByTestId("library-count").textContent).toBe("4 matches in 2 chats");
    expect(screen.getAllByRole("group", { name: /files/ }).map((row) => row.getAttribute("aria-label")))
      .toEqual([first.session.title, other.session.title]);
    const row = within(screen.getByTestId("library-row-a"));
    expect(row.getByRole("button", { name: "Rename" })).toBeTruthy();
    expect(row.getByText("[SRC]", { selector: "mark" })).toBeTruthy();
    const disclosure = row.getByText("1 more match in this chat");
    fireEvent.click(disclosure);
    expect(disclosure.parentElement?.textContent).toContain("Review files in [src]");
    fireEvent.click(row.getByRole("button", { name: "Open Index [src] files" }));
    expect(onOpenSession).toHaveBeenCalledWith("a", first.session.title);
  });

  it("continues a recent title filter in All chats and remembers the search on return", async () => {
    const older = hit("older", "A past conversation", "Found the parser");
    const client = Object.assign(new ContinuityTransport(), {
      searchSessions: vi.fn(async (query: string) => ({
        query, cursor: null, page: { items: query === "parser" ? [older] : [] },
      })),
    });
    render(<App makeTransport={() => client as unknown as DesktopTransport} />);
    await screen.findByLabelText("codypendentd connected");
    fireEvent.click(screen.getByLabelText("Filter recent chats"));
    const filter = screen.getByRole("searchbox");
    fireEvent.change(filter, { target: { value: " parser " } });
    fireEvent.keyDown(filter, { key: "Enter", isComposing: true });
    expect(screen.queryByLabelText("Search sessions")).toBeNull();
    expect(client.searchSessions).not.toHaveBeenCalled();
    fireEvent.keyDown(filter, { key: "Enter" });
    const search = screen.getByLabelText("Search sessions") as HTMLInputElement;
    expect(search.value).toBe("parser");
    expect(document.activeElement).toBe(search);
    const open = await screen.findByLabelText("Open A past conversation");
    await act(async () => fireEvent.click(open));
    expect(screen.getByText("A past conversation", { selector: ".workspace-title" })).toBeTruthy();
    fireEvent.keyDown(window, { key: "Escape" });
    const restored = screen.getByLabelText("Search sessions") as HTMLInputElement;
    expect(restored.value).toBe("parser");
    fireEvent.keyDown(restored, { key: "Escape", isComposing: true });
    expect(restored.value).toBe("parser");
    fireEvent.click(screen.getByLabelText("Clear search"));
    expect(document.activeElement).toBe(restored);
    expect(restored.value).toBe("");
    await screen.findByText("No recent chats");
    expect(client.searchSessions).toHaveBeenLastCalledWith("", null);
  });
});
