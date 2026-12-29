import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ArrowDownToLine, History, RefreshCw } from "lucide-react";
import { canCloseWorkbench } from "./editorGuard.js";
import { requirePageKey } from "./pageKey.js";
import "./studio.css";

interface Status {
  version: string; build: string; running: string; installed: string;
  location: string; supported: boolean; previous: string | null;
}
interface Release { tagName: string; body: string; publishedAt: string; targetCommitish: string }

export function sameBuild(build: string, target: string) {
  const sha = build.split("+")[1];
  return !!sha && /^[a-f0-9]{7,40}$/i.test(sha) && target.startsWith(sha);
}

function useUpdates() {
  const [status, report] = useState<Status>();
  const [release, found] = useState<Release>();
  const [busy, wait] = useState("");
  const [error, fail] = useState("");
  const [choice, ask] = useState<string | null>();
  async function run(label: string, work: (pageKey: string) => Promise<void>) {
    wait(label); fail(""); ask(undefined);
    try { await work(requirePageKey()); }
    catch (e) { fail(String(e)); }
    finally { wait(""); }
  }
  const reload = () => run("Reading build…", async pageKey => {
    report(await invoke<Status>("update_status", { pageKey }));
  });
  useEffect(() => { void reload(); }, []);
  function check() {
    found(undefined);
    return run("Checking releases…", async pageKey => {
      found(await invoke<Release>("check_updates", { pageKey }));
    });
  }
  function install() {
    if (!status || choice === undefined || !canCloseWorkbench()) return;
    void run(choice ? "Downloading and verifying the release…" : "Restoring the previous build…", async pageKey => {
      report(await invoke<Status>("apply_update", { pageKey, tag: choice, expected: status.installed }));
      found(undefined);
    });
  }
  return { status, release, busy, error, choice, ask, check, reload, install };
}

function BuildDetails({ status }: { status: Status }) {
  return <>
    <b>{status.version} · {status.build.endsWith("-dirty") ? "Local build" : "Build"} {status.build.split("+").at(-1)}</b>
    <p style={{overflowWrap: "anywhere"}}>{status.location}</p>
    <p>Running <code>{status.running.slice(0, 12)}</code> · Installed <code>{status.installed.slice(0, 12)}</code></p>
    {status.running !== status.installed && <p role="status">The installed build changed. Quit and reopen Codypendent when your work is saved.</p>}
    {!status.supported && <p>In-place installation requires an Apple silicon app in Applications or the installed Linux x86_64 AppImage.</p>}
  </>;
}

export function Updates({ running }: { running: boolean }) {
  const { status, release, busy, error, choice, ask, check, reload, install } = useUpdates();
  const changed = status && status.running !== status.installed;
  const disabled = running || !!busy || changed || !status?.supported;
  return <section className="studio-page" aria-label="Desktop updates">
    <h3>Codypendent desktop</h3>
    {status && <BuildDetails status={status}/>}
    {busy && <p role="status">{busy}</p>}
    {error && <p role="alert">{error}</p>}
    <div className="studio-row">
      <button disabled={!!busy} onClick={status ? check : reload}><RefreshCw size={13}/>{status ? "Check for updates" : "Read build again"}</button>
      {status?.previous && <button disabled={disabled} onClick={() => ask(null)}><History size={13}/>Roll back to {status.previous.slice(0, 12)}</button>}
    </div>
    <p>Uses your GitHub CLI access to CodeHalwell/codypendent. Checks only when requested.</p>
    {release && status && <>
      <h3>Latest release · {release.tagName}</h3>
      <p>{release.publishedAt.slice(0, 10)} · {release.targetCommitish.slice(0, 12)}</p>
      {sameBuild(status.build, release.targetCommitish) ? <p>Running the release commit.</p> :
        <button disabled={disabled} onClick={() => ask(release.tagName)}><ArrowDownToLine size={14}/>Install {release.tagName}</button>}
      <pre>{release.body || "No release notes were published."}</pre>
    </>}
    {running && <p>Wait for the active run to finish before changing builds.</p>}
    {choice !== undefined && <section aria-label="Confirm build change">
      <h3>{choice ? "Install " + choice + "?" : "Restore the previous build?"}</h3>
      <p>This replaces the installed app and keeps a rollback copy. A published release may be older than a local build. Save your work and finish active runs first.</p>
      <div className="studio-row"><button disabled={disabled} onClick={install}>Confirm {choice ? "install" : "rollback"}</button>
        <button onClick={() => ask(undefined)}>Cancel</button></div>
    </section>}
  </section>;
}
