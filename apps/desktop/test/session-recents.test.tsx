import { act, fireEvent, render, renderHook, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { App } from "../src/App.js";
import * as notifications from "../src/osNotifications.js";
import type { DesktopTransport, SessionLifecycleOutcome, SessionRow, SessionSearchAnswer } from "../src/transport.js";
import { useDaemon } from "../src/useDaemon.js";
import { ContinuityTransport } from "./fixtures/ContinuityTransport.js";

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const original = {
  session_id: "a", title: "Original", state: "open",
  created_at: "2026-09-08T00:00:00Z", updated_at: "2026-09-08T00:00:00Z",
};
const renamed = { ...original, title: "Revised" };
const other = { ...original, session_id: "b", title: "Other" };
const remove = { type: "Delete", mode: { type: "RetentionPolicy" } } as const;

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => { resolve = done; });
  return { promise, resolve };
}

function fixture() {
  const transport = Object.assign(new ContinuityTransport(), {
    mutateSession: vi.fn<NonNullable<DesktopTransport["mutateSession"]>>(),
    searchSessions: vi.fn(async (query: string): Promise<SessionSearchAnswer> => ({
      query, cursor: null, page: { items: [{
        session: original, source: { type: "Title" }, scope: { type: "Session" },
        deep_link: { type: "Session", session_id: "a" }, score: 1, stable_identity: "a",
      }] },
    })),
  });
  transport.sessions.push(original, other);
  return { transport, connect: () => transport as unknown as DesktopTransport };
}

describe("session library and recent chats", () => {
  it("refreshes the current search if a pin completes after leaving and reopening All chats", async () => {
    vi.useFakeTimers();
    const { transport, connect } = fixture();
    const pending = deferred<SessionLifecycleOutcome>();
    transport.mutateSession.mockReturnValue(pending.promise);
    await act(async () => { render(<App makeTransport={connect} initialView="library" />); });
    await act(async () => vi.advanceTimersByTime(200));
    fireEvent.click(screen.getByRole("button", { name: "Pin" }));
    fireEvent.click(screen.getByLabelText("Sessions View"));
    fireEvent.click(screen.getByLabelText("Session Library View"));
    fireEvent.change(screen.getByLabelText("Search sessions"), { target: { value: "Original" } });
    await act(async () => vi.advanceTimersByTime(200));
    expect(screen.getByRole("button", { name: "Pin" })).toBeTruthy();
    const refresh = deferred<SessionSearchAnswer>();
    transport.searchSessions.mockReturnValueOnce(refresh.promise);
    const pinned = { ...original, pinned: true };
    await act(async () => pending.resolve({ outcome: "applied", session: pinned }));
    expect(transport.searchSessions).toHaveBeenCalledTimes(3);
    expect(transport.searchSessions).toHaveBeenLastCalledWith("Original", null);
    expect(screen.getByRole("button", { name: "Unpin" })).toBeTruthy();
    await act(async () => refresh.resolve({ query: "Original", cursor: null, page: { items: [] } }));
    expect(screen.getByTestId("library-empty")).toBeTruthy();
  });

  it("updates a filter, header and notification title when a rename finishes after leaving All chats", async () => {
    const sink = vi.spyOn(notifications, "defaultNotificationSink");
    const { transport, connect } = fixture();
    transport.sessions.push({ ...original, session_id: "closed", title: "Finished", state: "Closed" });
    const pending = deferred<SessionLifecycleOutcome>();
    transport.mutateSession.mockReturnValue(pending.promise);
    render(<App makeTransport={connect} />);
    const closed = await screen.findByRole("button", { name: "Session Finished" });
    expect((closed as HTMLButtonElement).disabled).toBe(true);
    await act(async () => fireEvent.click(screen.getByLabelText("Session Original")));
    fireEvent.click(screen.getByLabelText("Filter recent chats"));
    const filter = screen.getByRole("searchbox", { name: "Filter recent chats" });
    fireEvent.change(filter, { target: { value: "original" } });
    fireEvent.click(screen.getByLabelText("Session Library View"));
    fireEvent.click(await screen.findByRole("button", { name: "Rename" }));
    const input = screen.getByRole("textbox", { name: "Rename session" });
    fireEvent.change(input, { target: { value: renamed.title } });
    fireEvent.keyDown(input, { key: "Enter" });
    expect(transport.mutateSession).toHaveBeenCalledWith("a", { type: "Rename", title: "Revised" });
    fireEvent.click(screen.getByLabelText("Sessions View"));
    expect(screen.getByText("Original", { selector: ".workspace-title" })).toBeTruthy();
    await act(async () => pending.resolve({ outcome: "applied", session: renamed }));
    expect(screen.getByText("Revised", { selector: ".workspace-title" })).toBeTruthy();
    expect(screen.queryByLabelText("Session Original")).toBeNull();
    expect(screen.getByText("No matching chats")).toBeTruthy();
    fireEvent.change(filter, { target: { value: "rev" } });
    expect(screen.getByLabelText("Session Revised")).toBeTruthy();
    expect(sink.mock.calls[0][0]?.("a")).toBe("Revised");
  });

  it("reorders recents across the list boundary and backfills after deletion", async () => {
    const { transport, connect } = fixture();
    const rows = Array.from({ length: 51 }, (_, index) => ({ ...original, session_id: String(index + 1) }));
    transport.listSessions = async () => rows.slice(0, 50);
    const { result } = renderHook(() => useDaemon(connect));
    await waitFor(() => expect(result.current.state.sessions).toHaveLength(50));
    for (const id of ["49", "51"]) {
      const session = { ...renamed, session_id: id, updated_at: "2026-12-10T00:00:00Z" };
      rows.splice(rows.findIndex(row => row.session_id === id), 1);
      rows.unshift(session);
      transport.mutateSession.mockResolvedValueOnce({ outcome: "applied", session });
      await act(async () => { await result.current.mutateSession(id, { type: "Rename", title: session.title }); });
      expect(result.current.state.sessions[0].id).toBe(id);
    }
    rows.shift();
    transport.mutateSession.mockResolvedValueOnce({ outcome: "deleted", session_id: "51", tombstoned: true });
    await act(async () => { await result.current.mutateSession("51", remove); });
    expect(result.current.state.sessions.map(row => row.id)).toEqual(rows.map(row => row.session_id));
  });

  it("merges accepted changes into a late list while preserving unrelated rows and the active session", async () => {
    const { transport, connect } = fixture();
    const read = deferred<SessionRow[]>();
    transport.listSessions = () => read.promise;
    transport.mutateSession.mockResolvedValueOnce({ outcome: "applied", session: renamed })
      .mockResolvedValueOnce({ outcome: "deleted", session_id: "b", tombstoned: true });
    const { result } = renderHook(() => useDaemon(connect));
    await waitFor(() => expect(result.current.state.status).toBe("connected"));
    await act(async () => {
      await result.current.selectSession("a", original.title);
      await result.current.mutateSession("a", { type: "Rename", title: renamed.title });
      await result.current.mutateSession("b", remove);
    });
    expect(result.current.state.activeSessionTitle).toBe("Revised");
    await act(async () => read.resolve([original, other, { ...other, session_id: "c", title: "Third" }]));
    expect(result.current.state.sessions.map((row) => row.title)).toEqual(["Revised", "Third"]);
    expect(result.current.state.activeSessionId).toBe("a");
    expect(result.current.state.sessionAttachmentConfirmed).toBe(true);
  });

  it("clears a deleted attachment, ignores its delayed frames and starts the next prompt in a new chat", async () => {
    const { transport, connect } = fixture();
    transport.mutateSession.mockResolvedValue({ outcome: "deleted", session_id: "a", tombstoned: true });
    const { result } = renderHook(() => useDaemon(connect));
    await waitFor(() => expect(result.current.state.sessions).toHaveLength(2));
    await act(async () => { await result.current.selectSession("a"); });
    act(() => transport.emit("a", { type: "NoteAppended", text: "Previous chat" }));
    transport.sessions.shift();
    await act(async () => { await result.current.mutateSession("a", remove); });
    act(() => transport.emit("a", { type: "NoteAppended", text: "Delayed" }));
    expect(result.current.state.activeSessionId).toBeNull();
    expect(result.current.state.activeSessionTitle).toBeUndefined();
    expect(result.current.state.transcript).toEqual([]);
    expect(result.current.state.sessions.map((row) => row.id)).toEqual(["b"]);
    await act(async () => { await result.current.submit("Fresh"); });
    expect(transport.starts[0].sessionId).toBeNull();
  });

  it("ignores a deleted receipt from a replaced connection, even when the transport is reused", async () => {
    const { transport, connect } = fixture();
    const pending = deferred<SessionLifecycleOutcome>();
    transport.mutateSession.mockReturnValue(pending.promise);
    const { result } = renderHook(() => useDaemon(connect));
    await waitFor(() => expect(result.current.state.sessions).toHaveLength(2));
    const mutation = result.current.mutateSession("a", remove);
    act(() => { void result.current.reconnect(); });
    await waitFor(() => expect(result.current.state.connectionEpoch).toBe(2));
    await act(async () => {
      pending.resolve({ outcome: "deleted", session_id: "a", tombstoned: false });
      await mutation;
    });
    expect(result.current.state.sessions.map((row) => row.id)).toEqual(["a", "b"]);
  });
});
