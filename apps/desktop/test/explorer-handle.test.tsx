import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { ExplorerHandle } from "../src/components/workbench/ExplorerHandle.js";

it("keeps the Explorer width across remounts and reserves room for the editor", () => {
  const key = "codypendent.desktop.explorerWidth";
  const size = vi.spyOn(Element.prototype, "clientWidth", "get").mockReturnValue(800);
  const mount = () => render(<div><ExplorerHandle /></div>);
  const handle = () => screen.getByRole("separator", { name: "Resize Explorer" });
  try {
    const view = mount();
    const initial = Number(handle().getAttribute("aria-valuenow"));
    fireEvent.keyDown(handle(), { key: "ArrowRight" });
    expect(handle().parentElement!.style.getPropertyValue("--ide-explorer-width")).toBe(initial + 16 + "px");
    view.unmount();
    mount();
    expect(handle().getAttribute("aria-valuenow")).toBe(String(initial + 16));
    fireEvent.keyDown(handle(), { key: "End" });
    expect(handle().getAttribute("aria-valuenow")).toBe("540");
    fireEvent.doubleClick(handle());
    expect(handle().getAttribute("aria-valuenow")).toBe(String(initial));
    expect(localStorage.getItem(key)).toBeNull();
  } finally {
    size.mockRestore();
    localStorage.removeItem(key);
  }
});
