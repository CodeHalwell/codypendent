import { useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { Columns2, Pencil, Plus, X } from "lucide-react";
import { attachShells, detachShells } from "./shellPool.js";
import { stopSharing } from "./sharedTerminal.js";

interface Tab {
  id: number;
  name: string;
}
interface Props {
  active: boolean;
  repository: string;
  children: (active: boolean, id: number) => ReactNode;
}

function label(id: number) {
  return { id, name: "Shell " + id };
}

function TabName({ tab, change }: { tab: Tab; change: (name: string) => void }) {
  const [editing, edit] = useState(false);
  if (!editing)
    return (
      <button type="button" aria-label={"Rename " + tab.name} onClick={() => edit(true)}>
        <Pencil size={12} />
      </button>
    );
  return (
    <input
      autoFocus
      aria-label="Terminal name"
      maxLength={40}
      defaultValue={tab.name}
      onFocus={(e) => e.target.select()}
      onBlur={(event) => {
        change(event.currentTarget.value.trim() || tab.name);
        edit(false);
      }}
      onKeyDown={(e) => {
        e.stopPropagation();
        if (e.key === "Escape") {
          e.currentTarget.value = tab.name;
          e.currentTarget.blur();
        }
        if (e.key === "Enter") e.currentTarget.blur();
      }}
    />
  );
}

export function ShellDeck({ active, repository, children }: Props) {
  const [tabs, write] = useState([label(1)]);
  const next = useRef(1);
  const [selected, select] = useState(1);
  const [other, split] = useState<number | null>(null);
  const choose = (id: number, beside: number | null = null) => {
    stopSharing(repository);
    select(id);
    split(beside);
  };
  const add = (dual: boolean) => {
    const tab = label(++next.current);
    write([...tabs, tab]);
    choose(tab.id, dual ? selected : null);
  };
  const close = (id: number) => {
    const rest = tabs.filter((tab) => tab.id !== id);
    if (!rest.length) rest.push(label(++next.current));
    write(rest);
    if (id === selected) choose(other ?? rest.at(-1)!.id);
    else if (id === other) split(null);
  };
  return (
    <div className="shell-deck" hidden={!active}>
      <div className="shell-tabs" role="group" aria-label="Terminal sessions">
        {tabs.map((tab) => (
          <div key={tab.id} data-open={tab.id === selected || tab.id === other}>
            <button type="button" title={tab.name} aria-pressed={tab.id === selected} onClick={() => choose(tab.id)}>
              {tab.name}
            </button>
            {tab.id === selected && (
              <TabName tab={tab} change={(name) => write(tabs.map((t) => (t === tab ? { ...tab, name } : t)))} />
            )}
            <button type="button" aria-label={"End " + tab.name} title="End shell" onClick={() => close(tab.id)}>
              <X size={12} />
            </button>
          </div>
        ))}
        <button
          type="button"
          disabled={tabs.length >= 8}
          aria-label="New terminal"
          title="New terminal"
          onClick={() => add(false)}
        >
          <Plus size={15} />
        </button>
        <button
          type="button"
          disabled={!other && tabs.length >= 8}
          aria-label={other ? "Unsplit terminal" : "Split terminal"}
          title={other ? "Return to single terminal" : "Split terminal"}
          aria-pressed={!!other}
          onClick={() => (other ? choose(selected) : add(true))}
        >
          <Columns2 size={14} />
        </button>
      </div>
      <div className="shell-panes">
        {tabs.map((tab) => (
          <div key={tab.id} hidden={tab.id !== selected && tab.id !== other} className="shell-pane">
            {children(active && (tab.id === selected || tab.id === other), tab.id)}
          </div>
        ))}
      </div>
    </div>
  );
}

export function PersistentShells(props: Props) {
  const host = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const target = host.current!;
    return () => detachShells(props.repository, target);
  }, [props.repository]);
  useLayoutEffect(() => {
    const root = attachShells(props.repository, host.current!);
    root.render(<ShellDeck {...props} />);
    if (props.active) window.dispatchEvent(new Event("resize"));
  }, [props]);
  return <div ref={host} className="shell-surface" hidden={!props.active} />;
}
