import { useCallback, useEffect, useRef, useState } from "react";
import { describeError, localConfigClient, type LocalConfigClient } from "./components/localConfig.js";
import { subscribeModelCatalog } from "./modelCatalogEvents.js";

type DiscoveryClient = Pick<LocalConfigClient, "discoverModels" | "listModels">;
type DiscoveryPhase = "idle" | "scanning" | "complete" | "failed";

class DiscoveryRun {
  cancelled = false;
  complete = false;
  private unsubscribe?: () => void;
  private readonly waiters = new Set<() => void>();
  private hasConfiguredModels = false;
  private catalogRead = 0;
  private catalogTask: Promise<void> = Promise.resolve();
  private catalogPending = false;

  subscribe(unsubscribe: () => void) {
    if (this.cancelled) unsubscribe();
    else this.unsubscribe = unsubscribe;
  }

  changed() {
    for (const resolve of this.waiters) resolve();
    this.waiters.clear();
  }

  finish() { this.complete = true; this.changed(); }
  cancel() { this.cancelled = true; this.unsubscribe?.(); this.changed(); }

  private ownsRead(generation: number) { return !this.cancelled && generation === this.catalogRead; }

  refreshModels(
    client: DiscoveryClient,
    error: (message: string | null) => void,
    configured: (exists: boolean) => void,
  ) {
    const generation = ++this.catalogRead;
    // `hasConfiguredModels` deliberately survives a failed replacing read: the
    // previous successful read proved the catalog non-empty, and a transient
    // read error must not re-close the submit gate.
    this.catalogPending = true;
    this.catalogTask = this.readModels(client, error, configured, generation);
    return this.catalogTask;
  }

  private async readModels(
    client: DiscoveryClient,
    error: (message: string | null) => void,
    configured: (exists: boolean) => void,
    generation: number,
  ) {
    try {
      const view = await client.listModels();
      if (!this.ownsRead(generation)) return;
      this.hasConfiguredModels = view.models.length > 0;
      configured(this.hasConfiguredModels);
      error(null);
    } catch (failure) {
      if (this.ownsRead(generation)) error(`Could not read configured models: ${describeError(failure)}`);
    } finally {
      if (this.ownsRead(generation)) { this.catalogPending = false; this.changed(); }
    }
  }

  async settleModels() {
    let task: Promise<void>;
    do {
      task = this.catalogTask;
      await task;
    } while (!this.cancelled && task !== this.catalogTask);
  }

  get settledEmpty() { return this.complete && !this.catalogPending && !this.hasConfiguredModels; }

  async waitForModel(available: () => boolean): Promise<boolean> {
    while (!this.cancelled && !available() && !this.hasConfiguredModels && (!this.complete || this.catalogPending)) {
      await new Promise<void>((resolve) => { this.waiters.add(resolve); });
    }
    return !this.cancelled && (available() || this.hasConfiguredModels);
  }
}

interface DiscoveryObserver {
  changed: () => Promise<void>;
  refreshModels: () => Promise<void>;
  error: (message: string) => void;
  settled: (phase: DiscoveryPhase) => void;
}

async function scanModels(run: DiscoveryRun, client: DiscoveryClient, observer: DiscoveryObserver) {
  try {
    run.subscribe(await subscribeModelCatalog(observer.changed, () => !run.cancelled));
  } catch (error) {
    if (!run.cancelled) observer.error(`Could not receive model updates: ${describeError(error)}`);
  }
  if (run.cancelled) return;
  void observer.refreshModels();
  let phase: DiscoveryPhase = "complete";
  try {
    await client.discoverModels?.(true);
  } catch (error) {
    if (!run.cancelled) {
      observer.error(`Could not finish finding models: ${describeError(error)}`);
      phase = "failed";
    }
  } finally {
    await observer.changed();
    await run.settleModels();
    run.finish();
    if (!run.cancelled) observer.settled(phase);
  }
}

export function useStartupModelDiscovery(enabled: boolean, client: DiscoveryClient = localConfigClient, connectionEpoch = 0) {
  const [phase, setPhase] = useState<DiscoveryPhase>("idle");
  const [error, setError] = useState<string | null>(null);
  const [catalogError, setCatalogError] = useState<string | null>(null);
  const [catalogRevision, setCatalogRevision] = useState(0);
  const [attempt, setAttempt] = useState(0);
  const [configuredModels, setConfiguredModels] = useState(false);
  const current = useRef<DiscoveryRun | null>(null);
  useEffect(() => {
    if (!enabled) { setPhase("idle"); return; }
    const run = new DiscoveryRun();
    current.current = run;
    setPhase("scanning"); setError(null); setCatalogError(null);
    const refreshModels = () => run.refreshModels(client, setCatalogError, setConfiguredModels);
    const changed = async () => {
      if (run.cancelled) return;
      setCatalogRevision((revision) => revision + 1);
      await refreshModels();
    };
    void scanModels(run, client, { changed, refreshModels, error: setError, settled: setPhase });
    return () => { run.cancel(); if (current.current === run) current.current = null; };
  }, [enabled, client, attempt, connectionEpoch]);
  const notifySelection = useCallback(() => current.current?.changed(), []);
  const waitForModel = useCallback(async (available: () => boolean) => {
    const run = current.current;
    if (!run) return true;
    if (run.settledEmpty && !available()) await run.refreshModels(client, setCatalogError, setConfiguredModels);
    return await run.waitForModel(available) && current.current === run;
  }, [client]);
  const retry = useCallback(() => setAttempt((value) => value + 1), []);
  return { pending: phase === "scanning", settled: phase === "complete" || phase === "failed",
    error: error ?? catalogError, catalogRevision, configuredModels, notifySelection, waitForModel, retry };
}
