import type { ReviewTask } from "./ReviewRepair.js";
import { useSyncExternalStore } from "react";
import type { Run } from "./developerTools.js";

export type Target = Extract<Run, { kind: "test" }>;
type Outcome = { passed: boolean; at: number };
export type Evidence = { test: Target; latest: Outcome; previous?: Outcome };

const event = "cody-test-history";
const key = (repository: string) => "codypendent.test-history.v1." + repository;
const volatile = new Map<string, string>();
export type RepairTarget = Target | ReviewTask;
const pending = new Map<string, RepairTarget>();
const runners = ["unittest", "pytest", "cargo", "node", "vitest"];
const id = (t: Target) => JSON.stringify([t.runner, t.path, t.name, t.coverage]);

function subscribe(update: () => void) {
  window.addEventListener(event, update);
  window.addEventListener("storage", update);
  return () => {
    window.removeEventListener(event, update);
    window.removeEventListener("storage", update);
  };
}

function read(repository: string) {
  try {
    return volatile.get(repository) ?? localStorage.getItem(key(repository)) ?? "[]";
  } catch { return volatile.get(repository) ?? "[]"; }
}

function valid(test: Target) {
  return test.kind === "test" && runners.includes(test.runner)
    && typeof test.path === "string" && test.path.length <= 4096
    && typeof test.name === "string" && test.name.length <= 4096 && typeof test.coverage === "boolean";
}

function validOutcome(record: Outcome) {
  return typeof record.passed === "boolean" && Number.isFinite(record.at);
}

function records(raw: string): Evidence[] {
  try {
    const list: Evidence[] = JSON.parse(raw);
    return list.slice(0, 12).filter(r => valid(r.test) && validOutcome(r.latest) && (!r.previous || validOutcome(r.previous)));
  } catch { return []; }
}

export function useEvidence(repository: string) {
  return records(useSyncExternalStore(subscribe, () => read(repository)));
}

function write(repository: string, records: Evidence[]) {
  const raw = JSON.stringify(records);
  try {
    localStorage.setItem(key(repository), raw);
    volatile.delete(repository);
  } catch { volatile.set(repository, raw); }
  window.dispatchEvent(new Event(event));
}

export function recordTest(repository: string, test: Target, passed: boolean) {
  const current = records(read(repository));
  const same = (row: Evidence) => id(row.test) === id(test);
  const latest = { passed, at: Date.now() };
  const previous = current.find(same)?.latest;
  write(repository, [{ test, latest, previous }, ...current.filter(r => !same(r))].slice(0, 12));
}

export function clearTests(repository: string) {
  pending.delete(repository);
  write(repository, []);
}

export function useRepair(repository: string) {
  return useSyncExternalStore(subscribe, () => pending.get(repository));
}

export function requestRepair(repository: string, target?: RepairTarget) {
  if (target) {
    pending.set(repository, target);
    if (target.kind === "verification") { window.dispatchEvent(new Event(event)); return; }
    // The repair can come from an older failure. Preselect that exact case for
    // patch verification without manufacturing a new run or changing timestamps.
    const history = records(read(repository));
    const index = history.findIndex(row => id(row.test) === id(target));
    if (index > 0) {
      history.unshift(...history.splice(index, 1));
      return write(repository, history);
    }
  } else pending.delete(repository);
  window.dispatchEvent(new Event(event));
}

export function repairPrompt(test: RepairTarget) {
  if (test.kind === "verification") return test.objective;
  return "Reproduce the failed " + test.runner + " test in " + JSON.stringify(test.path)
    + (test.name ? " at " + JSON.stringify(test.name) : "")
    + ". Check the failing behaviour against the intended contract. Apply a minimal fix without weakening tests. "
    + "Re-run the same case and affected tests. Report commands, before and after results, and any unverified parts.";
}

export function testLabel(test: Target) {
  return [test.runner, test.path, test.name, test.coverage ? "coverage" : ""].filter(Boolean).join(" · ");
}
