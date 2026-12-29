import { useEffect, useRef, useSyncExternalStore } from "react";

type Bindings = Record<string, string>;
const storage = "codypendent.keymap.v1";
const changed = "cody-keymap";
const combination = /^(?:Ctrl|Cmd)\+(?:Alt\+Shift\+|Alt\+|Shift\+)[A-Z0-9]$/;
const reserved = /^(?:Ctrl|Cmd)\+Shift\+[BFIKNOPQRSTWZ]$/;

export function keyChord(event: KeyboardEvent) {
  if (event.ctrlKey === event.metaKey || !(event.altKey || event.shiftKey)) return "";
  if (!/^(?:Key[A-Z]|Digit[0-9])$/.test(event.code)) return "";
  return [event.metaKey ? "Cmd" : "Ctrl", event.altKey && "Alt", event.shiftKey && "Shift",
    event.code.replace(/^(Key|Digit)/, "")].filter(Boolean).join("+");
}

function read() {
  try { return localStorage.getItem(storage) ?? "{}"; } catch { return "{}"; }
}
function parse(raw: string): Bindings {
  try {
    return Object.fromEntries(Object.entries<string>(JSON.parse(raw)).filter(([, value]) =>
      typeof value === "string" && combination.test(value) && !reserved.test(value)));
  } catch { return {}; }
}
function subscribe(listener: () => void) {
  window.addEventListener("storage", listener);
  window.addEventListener(changed, listener);
  return () => {
    window.removeEventListener("storage", listener);
    window.removeEventListener(changed, listener);
  };
}
export function useBindings() {
  return parse(useSyncExternalStore(subscribe, read));
}

export function bindShortcut(id: string, key: string, extensions: Array<string | undefined>) {
  const map = parse(read());
  delete map[id];
  if (key) {
    if (!combination.test(key)) throw Error("Hold Ctrl or Cmd, plus Alt or Shift, and press a letter or digit.");
    if (reserved.test(key)) throw Error("This shortcut belongs to the editor or app menu.");
    if (Object.values(map).includes(key) || extensions.includes(key)) throw Error("That shortcut is already in use.");
    map[id] = key;
  }
  localStorage.setItem(storage, JSON.stringify(map));
  window.dispatchEvent(new Event(changed));
}

function shiftGesture(open: () => void) {
  let down = 0, last = -Infinity;
  const reset = () => { down = 0; last = -Infinity; };
  const start = (e: KeyboardEvent) => {
    if (e.key !== "Shift" || e.ctrlKey || e.altKey || e.metaKey || e.isComposing || e.defaultPrevented) reset();
    else if (!e.repeat) down = Date.now();
  };
  const end = (e: KeyboardEvent) => {
    if (e.key !== "Shift" || !down || Date.now() - down > 350) return reset();
    down = 0;
    if (Date.now() - last > 380) { last = Date.now(); return; }
    reset();
    open();
  };
  window.addEventListener("keydown", start, true);
  window.addEventListener("keyup", end, true);
  window.addEventListener("blur", reset);
  return () => {
    window.removeEventListener("keydown", start, true);
    window.removeEventListener("keyup", end, true);
    window.removeEventListener("blur", reset);
  };
}

export function useStudioKeys(run: (id: string) => void, available: string[], extensions: Array<string | undefined>) {
  const bindings = useBindings();
  const latest = useRef({ run, available, extensions, bindings });
  latest.current = { run, available, extensions, bindings };
  useEffect(() => {
    const dispatch = (id: string) => {
      if (document.querySelector('[role="dialog"][aria-modal="true"], [role="alertdialog"], [data-recording-key]')) return false;
      if (!latest.current.available.includes(id)) return false;
      latest.current.run(id);
      return true;
    };
    const cleanup = shiftGesture(() => dispatch("editor:everywhere"));
    const handle = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.repeat || event.isComposing) return;
      const key = keyChord(event);
      if (!key || latest.current.extensions.includes(key)) return;
      const id = Object.keys(latest.current.bindings).find(k => latest.current.bindings[k] === key);
      if (id && dispatch(id)) {
        event.preventDefault();
        event.stopPropagation();
      }
    };
    window.addEventListener("keydown", handle, true);
    return () => { cleanup(); window.removeEventListener("keydown", handle, true); };
  }, []);
  return bindings;
}
