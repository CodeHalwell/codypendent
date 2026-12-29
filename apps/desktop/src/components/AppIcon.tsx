import { createContext, useCallback, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Check } from "lucide-react";
import { useFocusTrap } from "../useFocusTrap.js";
import { shellAvailable } from "./localConfig.js";
import { requirePageKey } from "./workbench/pageKey.js";
import "./AppIcon.css";

const icons = {
  midnight: "Midnight", ember: "Ember", petrol: "Petrol",
  cobalt: "Cobalt", lilac: "Lilac", mint: "Mint",
  rose: "Rose", graphite: "Graphite", fold: "Fold",
};
type Icon = keyof typeof icons;
const defaultIcon: Icon = "midnight";
const key = "codypendent.appIcon";
const source = (id: Icon) => "/icons/" + id + ".png";
const IconContext = createContext<{ icon: Icon; open: () => void }>({ icon: defaultIcon, open: () => {} });

function savedIcon(): Icon {
  try {
    const value = localStorage.getItem(key);
    if (value && Object.hasOwn(icons, value)) return value as Icon;
  } catch { /* Storage can be disabled by the webview. */ }
  return defaultIcon;
}

async function updateDock(icon: Icon) {
  try {
    await invoke("set_app_icon", { icon, pageKey: requirePageKey() });
    return true;
  } catch {
    return false;
  }
}

function useDockIcon(icon: Icon) {
  const [failed, setFailed] = useState(false);
  const [revision, retry] = useState(0);
  const pending = useRef(Promise.resolve());
  useEffect(() => {
    if (!shellAvailable()) return;
    let active = true;
    const apply = () => {
      pending.current = pending.current.then(async () => {
        if (!active) return;
        const updated = await updateDock(icon);
        if (active) setFailed(!updated);
      });
    };
    window.addEventListener("cody-workbench-ready", apply);
    if (window.__CODY_WORKBENCH_PAGE__) apply();
    return () => {
      active = false;
      window.removeEventListener("cody-workbench-ready", apply);
    };
  }, [icon, revision]);
  return { failed, retry: () => retry(n => n + 1) };
}

export function AppIconProvider({ children, open, setOpen }: {
  children: ReactNode; open: boolean; setOpen: (open: boolean) => void;
}) {
  const [icon, setIcon] = useState(savedIcon);
  const [temporary, setTemporary] = useState(false);
  const dock = useDockIcon(icon);
  const show = useCallback(() => setOpen(true), [setOpen]);
  const value = useMemo(() => ({ icon, open: show }), [icon, show]);
  useLayoutEffect(() => {
    const root = document.documentElement.style;
    const link = document.querySelector<HTMLLinkElement>('link[rel="icon"]');
    const previous = link?.getAttribute("href");
    root.setProperty("--cody-app-icon", 'url("' + source(icon) + '")');
    if (link) link.href = source(icon);
    return () => {
      root.removeProperty("--cody-app-icon");
      if (link && previous) link.href = previous;
    };
  }, [icon]);
  function select(id: Icon) {
    setIcon(id);
    try {
      localStorage.setItem(key, id);
      setTemporary(false);
    } catch { setTemporary(true); }
  }
  return <IconContext.Provider value={value}>
    {children}
    {open && <IconPicker onSelect={select} onClose={() => setOpen(false)}>
      {temporary && <p role="status">Storage is unavailable. This choice lasts until you close the app.</p>}
      {dock.failed && <p role="alert">Could not update the Dock icon. <button type="button" onClick={dock.retry}>Retry</button></p>}
    </IconPicker>}
  </IconContext.Provider>;
}

export function AppMark({ size, className }: { size: number; className?: string }) {
  return <img src={source(useContext(IconContext).icon)} alt="" className={className} width={size} height={size} />;
}

export function AppIconSetting() {
  const { icon, open } = useContext(IconContext);
  return <button type="button" className="app-icon-setting" aria-haspopup="dialog" onClick={open}>
    <AppMark size={34} /><span>App icon</span><span>{icons[icon]}</span>
  </button>;
}

export function useIconPicker() {
  return useContext(IconContext).open;
}

function IconPicker({ children, onSelect, onClose }: {
  children: ReactNode; onSelect: (id: Icon) => void; onClose: () => void;
}) {
  const dialog = useRef<HTMLDivElement>(null);
  const selected = useRef<HTMLInputElement>(null);
  const { icon } = useContext(IconContext);
  useFocusTrap(dialog, { active: true, initialFocus: selected, onEscape: onClose });
  return <div className="app-icon-backdrop" onClick={e => { if (e.target === e.currentTarget) onClose(); }}>
    <div ref={dialog} className="app-icon-picker" role="dialog" aria-modal="true" aria-label="App icon">
      <h2>App icon</h2>
      <p>Choose a Terminal Cat colour or the original Fold icon.</p>
      <div className="app-icon-grid" role="radiogroup" aria-label="App icon">
        {(Object.keys(icons) as Icon[]).map(id => <label key={id} data-selected={id === icon}>
          <input type="radio" name="app-icon" value={id} checked={id === icon}
            ref={id === icon ? selected : undefined} onChange={() => onSelect(id)} />
          <img src={source(id)} alt="" width={70} height={70} />
          {id === icon && <Check size={13} strokeWidth={3} aria-hidden />}
          {icons[id]}
        </label>)}
      </div>
      {shellAvailable() && navigator.platform.startsWith("Mac") &&
        <p>The Dock follows your choice while Codypendent is open. Finder keeps Midnight.</p>}
      {children}
      <footer>
        <button type="button" disabled={icon === defaultIcon} onClick={() => onSelect(defaultIcon)}>Restore Midnight</button>
        <button type="button" onClick={onClose}>Done</button>
      </footer>
    </div>
  </div>;
}
