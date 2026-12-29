import { useLayoutEffect, useRef, useState } from "react";

const key = "codypendent.desktop.explorerWidth";
const minimum = 184;

function savedWidth() {
  try {
    const width = Number(localStorage.getItem(key));
    if (Number.isSafeInteger(width) && width >= minimum) return width;
  } catch { /* session only */ }
  return null;
}

export function ExplorerHandle() {
  const handle = useRef<HTMLDivElement>(null);
  const [preferred, setPreferred] = useState(savedWidth);
  const [available, setAvailable] = useState(0);
  const max = Math.max(minimum, Math.floor(available - 260));
  const width = Math.min(max, preferred ?? Math.max(minimum, Math.min(248, Math.round(window.innerWidth * .156))));

  useLayoutEffect(() => {
    const centre = handle.current!.parentElement!;
    const measure = () => setAvailable(centre.clientWidth);
    measure();
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(measure);
    observer?.observe(centre);
    return () => observer?.disconnect();
  }, []);

  useLayoutEffect(() => {
    const centre = handle.current!.parentElement!;
    centre.style.setProperty("--ide-explorer-width", width + "px");
    return () => { centre.style.removeProperty("--ide-explorer-width"); };
  }, [width]);

  function resize(next: number | null) {
    const value = next === null ? null : Math.max(minimum, Math.min(max, Math.round(next)));
    setPreferred(value);
    try {
      if (value === null) localStorage.removeItem(key);
      else localStorage.setItem(key, String(value));
    } catch { /* session only */ }
  }

  return <div ref={handle} className="ide-handle ide-explorer-handle" role="separator"
    aria-label="Resize Explorer" aria-orientation="vertical" tabIndex={0}
    aria-valuemin={minimum} aria-valuemax={max} aria-valuenow={width} aria-valuetext={width + " pixels"}
    title="Drag to resize Explorer · Double-click to reset"
    onDoubleClick={() => resize(null)}
    onPointerDown={event => {
      if (event.button === 0) event.currentTarget.setPointerCapture(event.pointerId);
    }}
    onPointerMove={event => {
      if (!event.currentTarget.hasPointerCapture(event.pointerId)) return;
      resize(event.clientX - event.currentTarget.parentElement!.getBoundingClientRect().left);
    }}
    onKeyDown={event => {
      if (event.key === "ArrowLeft") resize(width - 16);
      else if (event.key === "ArrowRight") resize(width + 16);
      else if (event.key === "Home") resize(minimum);
      else if (event.key === "End") resize(max);
      else return;
      event.preventDefault();
    }} />;
}
