import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { Browser } from "../src/components/workbench/Browser.js";

function go(value: string) {
  fireEvent.change(screen.getByRole("textbox"), { target: { value } });
  fireEvent.click(screen.getByRole("button", { name: "Go" }));
}

it("loads only on submit, isolates scripts, and sends the loaded local address to the draft", () => {
  const onInspect = vi.fn();
  render(<Browser onInspect={onInspect} />);
  fireEvent.click(screen.getByRole("button", { name: "localhost:3000" }));
  expect(screen.queryByTitle("Page preview")).toBeNull();
  go("localhost:3000/example");
  const page = screen.getByTitle("Page preview");
  expect(page.getAttribute("src")).toBe("http://localhost:3000/example");
  expect(page.getAttribute("sandbox")).toBe("allow-scripts");
  expect(page.getAttribute("referrerpolicy")).toBe("no-referrer");
  fireEvent.change(screen.getByRole("textbox"), { target: { value: "other.test" } });
  fireEvent.click(screen.getByRole("button", { name: "Ask agent" }));
  expect(onInspect).toHaveBeenCalledWith("http://localhost:3000/example");
});

it("reloads the frame and follows only submitted entries when going back or forward", () => {
  render(<Browser onInspect={vi.fn()} />);
  go("127.0.0.1:5173");
  const local = screen.getByTitle("Page preview");
  fireEvent.click(screen.getByRole("button", { name: "Refresh page" }));
  expect(screen.getByTitle("Page preview")).not.toBe(local);
  go("example.test");
  expect(screen.getByTitle("Page preview").getAttribute("src")).toBe("https://example.test/");
  expect(screen.getByText(/block embedded/)).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Ask agent" })).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Back" }));
  expect(screen.getByTitle("Page preview").getAttribute("src")).toBe("http://127.0.0.1:5173/");
  fireEvent.click(screen.getByRole("button", { name: "Forward" }));
  expect(screen.getByTitle("Page preview").getAttribute("src")).toBe("https://example.test/");
  fireEvent.click(screen.getByRole("button", { name: "Back" }));
  go("localhost:3000");
  expect((screen.getByRole("button", { name: "Forward" }) as HTMLButtonElement).disabled).toBe(true);
});

it("rejects credentials, insecure remote sites, and non-web destinations", () => {
  render(<Browser onInspect={vi.fn()} />);
  for (const value of [
    "http://localhost.example", "http://localhost@outside.test", "https://user:password@example.test",
    "localhost:0", "file:///tmp/data", "javascript:alert(1)", "data:text/html,hello", "ftp://example.test",
  ]) {
    go(value);
    expect(screen.getByRole("alert")).toBeTruthy();
    expect(screen.queryByTitle("Page preview")).toBeNull();
  }
});

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
afterEach(() => {
  invoke.mockReset();
  delete window.__CODY_WORKBENCH_PAGE__;
});

const frame = {
  id: "view-1", url: "http://localhost:3000/", stage: "Reviewing page", control: "agent",
  image: "/9j/AA==", width: 1080, height: 720, step: 1, total: 1,
  dom: "body\n  main#panel", network: ["200  GET /app"], console: ["log  <b>ready</b>"],
};

it("shows live browser evidence and sends scaled input only after takeover", async () => {
  window.__CODY_WORKBENCH_PAGE__ = "page";
  let control = "agent";
  invoke.mockImplementation(async (_, args) => {
    if (args.command.action === "take") control = "human";
    if (args.command.action === "resume") control = "agent";
    return { ...frame, control };
  });
  render(<Browser sessionId="chat-1" active onInspect={vi.fn()} />);
  const image = await screen.findByRole("img", { name: "Browser session" });
  expect(image.getAttribute("src")).toBe("data:image/jpeg;base64,/9j/AA==");
  expect(screen.getByRole("link", { name: "Save screenshot" }).getAttribute("download")).toBe("browser.jpg");
  fireEvent.click(image);
  expect(invoke.mock.calls.every(([, args]) => args.command.action === "watch")).toBe(true);
  fireEvent.click(screen.getByRole("button", { name: "Take over" }));
  await screen.findByText("Your turn");
  vi.spyOn(image, "getBoundingClientRect").mockReturnValue(new DOMRect(30, 40, 540, 360));
  fireEvent.click(image, { clientX: 80, clientY: 100 });
  fireEvent.keyDown(image, { key: "Z" });
  for (const command of [{ action: "click", x: 100, y: 120 }, { action: "key", key: "Z" }]) {
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("browser_live", {
      pageKey: "page", id: "view-1", sessionId: "chat-1", command,
    }));
  }
  fireEvent.click(screen.getByRole("button", { name: "Resume agent" }));
  await screen.findByText("Live");
  for (const [tab, text] of [["DOM", /main#panel/], ["Console", /<b>ready<\/b>/], ["Network", /GET \/app/]] as const) {
    fireEvent.click(screen.getByRole("button", { name: tab }));
    expect(screen.getByText(text)).toBeTruthy();
  }
});

it("does not monitor inactive panes or show late frames from another chat", async () => {
  window.__CODY_WORKBENCH_PAGE__ = "page";
  let resolve!: (data: unknown) => void;
  invoke.mockReturnValueOnce(new Promise(done => { resolve = done; })).mockResolvedValue(null);
  const { rerender } = render(<Browser sessionId="first" active={false} onInspect={vi.fn()} />);
  expect(invoke).not.toHaveBeenCalled();
  rerender(<Browser sessionId="first" active onInspect={vi.fn()} />);
  await waitFor(() => expect(invoke).toHaveBeenCalled());
  rerender(<Browser sessionId="second" active onInspect={vi.fn()} />);
  await act(async () => resolve(frame));
  expect(screen.queryByRole("img", { name: "Browser session" })).toBeNull();
});
