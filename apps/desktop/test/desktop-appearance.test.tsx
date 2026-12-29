import { act, renderHook } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import { defaults, useMod } from "../src/components/workbench/preferences.js";

const key = "codypendent.workbench.v1";

afterEach(() => {
  localStorage.clear();
  history.replaceState(null, "", location.pathname);
});

it("applies a saved colour to the shell and keeps the settings in step across windows", () => {
  const saved = { ...defaults, accent: "midnight", mono: true };
  localStorage.setItem(key, JSON.stringify(saved));
  const { result, unmount } = renderHook(useMod);
  expect(document.body.dataset).toMatchObject({ accent: "midnight", cat: "true", mono: "true" });
  act(() => result.current.update({ accent: "amber", mono: false }));
  expect(document.body.dataset).toMatchObject({ accent: "amber", cat: "false", mono: "false" });
  expect(JSON.parse(localStorage.getItem(key)!)).toMatchObject({ accent: "amber", mono: false });
  unmount();
  expect(document.body.dataset.accent).toBeUndefined();
});

it("updates a detached Chat window without writing its stale settings back", () => {
  history.replaceState(null, "", "#studio-chat");
  const { result } = renderHook(useMod);
  expect(localStorage.getItem(key)).toBeNull();
  const saved = { ...defaults, accent: "petrol", compact: true };
  act(() => {
    localStorage.setItem(key, JSON.stringify(saved));
    window.dispatchEvent(new StorageEvent("storage", { key }));
  });
  expect(result.current.mod).toEqual(saved);
  expect(document.body.dataset.accent).toBe("petrol");
  act(() => {
    localStorage.clear();
    window.dispatchEvent(new StorageEvent("storage"));
  });
  expect(result.current.mod).toEqual(defaults);
  expect(localStorage.getItem(key)).toBeNull();
});
