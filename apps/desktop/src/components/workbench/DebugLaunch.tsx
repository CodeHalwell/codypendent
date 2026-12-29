import { useState } from "react";
import type { CpuProfile, ToolProps } from "./developerTools.js";

interface Settings {
  text: string;
  skipEntry: boolean;
}

function parseArguments(text: string): string[] | undefined {
  if (!text.trim()) return [];
  try {
    const args: unknown = JSON.parse(text);
    if (Array.isArray(args) && args.length <= 64 && args.every((arg) => typeof arg === "string")) return args;
  } catch {
    // Incomplete input while editing.
  }
  return undefined;
}

export function useLaunch(path: string) {
  const [entries, set] = useState(new Map<string, Settings>());
  const settings = entries.get(path) ?? { text: "", skipEntry: false };
  const args = parseArguments(settings.text);
  return {
    settings,
    args: args?.length ? { args } : {},
    error: args ? "" : "Enter a JSON array of up to 64 strings.",
    edit: (patch: Partial<Settings>) => set((old) => new Map(old).set(path, { ...settings, ...patch })),
  };
}

export function LaunchControls({ launch }: { launch: ReturnType<typeof useLaunch> }) {
  const { settings, edit, error } = launch;
  return (
    <details className="dev-suite" key="launch">
      <summary>
        Launch options {settings.text && " · custom arguments"} {settings.skipEntry && " · skip entry"}
      </summary>
      <label className="dev-row">
        Program arguments
        <input
          autoComplete="off"
          spellCheck={false}
          aria-invalid={!!error}
          placeholder='["--port", "8080", "a file.txt"]'
          value={settings.text}
          maxLength={16384}
          onChange={(e) => edit({ text: e.target.value })}
        />
      </label>
      {error && <div role="alert">{error}</div>}
      <label className="dev-row">
        <input type="checkbox" checked={!settings.skipEntry} onChange={(e) => edit({ skipEntry: !e.target.checked })} />
        Pause on entry when debugging
      </label>
      <p>
        Arguments are passed literally to both modes and kept in memory per file. Avoid secrets in process arguments.
      </p>
    </details>
  );
}

type Metric = "own" | "total" | "count";
type Location = CpuProfile["rows"][number];

function format(value: number, time: boolean) {
  if (!time) return String(value);
  if (value > 0 && value < 0.001) return "<0.001";
  return String(Number(value.toFixed(3)));
}

function ProfileRow({
  row,
  metric,
  largest,
  python,
  open,
}: {
  row: Location;
  metric: Metric;
  largest: number;
  python: boolean;
  open: ToolProps["onOpenFile"];
}) {
  return (
    <tr>
      <td>
        <button type="button" disabled={!open} onClick={() => open?.(row.path, row.line)}>
          <strong>{row.name}</strong>
          <bdi>
            {row.path}:{row.line}
          </bdi>
        </button>
        <meter min={0} max={largest || 1} value={row[metric]} aria-label={row.name + " relative cost"} />
      </td>
      <td>{format(row.own, python)}</td>
      <td>{format(row.total, python)}</td>
      {python && <td>{row.count}</td>}
    </tr>
  );
}

export function Hotspots({
  profile,
  entry,
  open,
}: {
  profile?: CpuProfile;
  entry: string;
  open: ToolProps["onOpenFile"];
}) {
  const [metric, sort] = useState<Metric>("own");
  const [filter, search] = useState("");
  if (!profile) return <p role="alert">The profiler ended before reporting any data.</p>;
  if (!profile.rows.length) return <p>No project functions were measured. Try a longer workload.</p>;
  const python = entry.endsWith(".py");
  const fields: [Metric, string][] = [
    ["own", "Self"],
    ["total", "Total"],
  ];
  if (python) fields.push(["count", "Calls"]);
  const rows = profile.rows
    .filter((row) => (row.name + " " + row.path).toLowerCase().includes(filter.trim().toLowerCase()))
    .sort((a, b) => b[metric] - a[metric]);
  return (
    <section className="dev-hotspots">
      <div className="dev-row">
        <h3>{python ? "Python cProfile · ms" : "Node V8 · samples"}</h3>
        <input
          aria-label="Filter functions"
          placeholder="Filter functions or files"
          value={filter}
          onChange={(e) => search(e.target.value)}
        />
      </div>
      <p>Self measures the function alone. Total includes callees. Select a function to open its source.</p>
      {profile.truncated && <p>Showing the 120 project functions with the highest self cost.</p>}
      <table aria-label="Profile hotspots">
        <thead>
          <tr>
            <th>Project function</th>
            {fields.map(([key, label]) => (
              <th key={key} aria-sort={key === metric ? "descending" : "none"}>
                <button type="button" onClick={() => sort(key)}>
                  {label}
                  {key === metric && " ↓"}
                </button>
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {rows.map((row, i) => (
            <ProfileRow key={i} row={row} metric={metric} largest={rows[0][metric]} python={python} open={open} />
          ))}
        </tbody>
      </table>
      {!rows.length && <p>No matching functions</p>}
    </section>
  );
}
