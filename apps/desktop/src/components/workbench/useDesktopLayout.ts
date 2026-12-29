import { useCallback, useEffect, useLayoutEffect, useState } from "react";
import type { Pane } from "./preferences.js";
import { canCloseWorkbench } from "./editorGuard.js";

export type Layout = "workbench" | "classic";
type Shell = "closed" | "hidden" | "open";
const key = "codypendent.desktop.layout";

export function useDesktopLayout(repository: string | null | undefined) {
  const [layout, setLayout] = useState<Layout>(() => {
    try { return localStorage.getItem(key) === "classic" ? "classic" : "workbench"; }
    catch { return "workbench"; }
  });
  const ide = layout === "workbench" && repository !== undefined;
  const [zen, setZen] = useState(false);
  const [selected, changePane] = useState<Pane | null>(null);
  const [shell, setShell] = useState<{ root: string | null | undefined; state: Shell }>({ root: repository, state: "closed" });
  const [tuiStarted, setTuiStarted] = useState(false);
  const tui = tuiStarted && shell.root === repository;
  const isTerminal = selected === "tui" || selected === "terminal";
  const pane = isTerminal && shell.root !== repository ? null : selected;
  const terminal = shell.root === repository ? shell.state : "closed";
  const setTerminal = useCallback((state: Shell) => setShell({ root: repository, state }), [repository]);
  const [consoleTab, setConsoleTab] = useState<"Terminal" | "Output" | "Problems">("Terminal");
  const [agent, setAgent] = useState<"split" | "chat" | "tools">("split");
  const endTui = () => {
    setTuiStarted(false);
    setAgent("split");
    changePane("files");
  };
  const [navigation, setNavigation] = useState(false);
  const [explorer, setExplorer] = useState(true);
  const toggleNavigation = useCallback(() => setNavigation(value => !value), []);
  const closeNavigation = useCallback(() => setNavigation(false), []);
  const revealAgent = useCallback(() => { setZen(false); setAgent("split"); }, []);

  useLayoutEffect(() => {
    // A PTY must never be automatically reopened for a different checkout.
    setZen(false);
    setTerminal("closed");
    setTuiStarted(false);
    changePane(current => current === "tui" || current === "terminal" ? null : current);
    setNavigation(false);
    setAgent("split");
  }, [setTerminal, layout]);

  const preparePane = useCallback((next:Pane | null) => {
    setAgent("split");
    setNavigation(false);
    if (next === "terminal") {
      setConsoleTab("Terminal");
      setTerminal("open");
      return true;
    }
    if (!next) setTerminal("closed");
    if (next === "files" && !zen) setExplorer(true);
    return false;
  }, [setTerminal, zen]);

  const setPane = useCallback((next: Pane | null) => {
    if (next === null && !canCloseWorkbench()) return false;
    if (next !== "files") setZen(false);
    if (ide && preparePane(next)) return true;
    if (next === "tui") setTuiStarted(true);
    if (!next) setTuiStarted(false);
    changePane(next);
    return true;
  }, [ide, preparePane]);

  useEffect(() => {
    const showEditor = () => {
      setPane("files");
      // The explorer covers the editor on very narrow screens.
      setExplorer(false);
    };
    window.addEventListener("cody-editor-blocked", showEditor);
    return () => window.removeEventListener("cody-editor-blocked", showEditor);
  }, [setPane]);

  const switchLayout = useCallback((next: Layout) => {
    if (next === layout || !canCloseWorkbench()) return;
    changePane(null);
    setLayout(next);
    try { localStorage.setItem(key, next); } catch { /* private window */ }
  }, [layout]);

  const toggleZen = () => {
    if (!zen) {
      changePane("files");
      setNavigation(false);
    }
    setZen(!zen);
  };
  return { layout, ide, zen, toggleZen, setZen, switchLayout, pane, setPane, tui, endTui, terminal, setTerminal, agent, setAgent, revealAgent,
    consoleTab, setConsoleTab, navigation, toggleNavigation, closeNavigation, explorer, setExplorer };
}

export type DesktopLayout = ReturnType<typeof useDesktopLayout>;
