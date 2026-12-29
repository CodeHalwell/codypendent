import { ArrowDown, ArrowLeft, ArrowRight, ArrowUpRight, Expand, ListTree, TestTube2, Workflow } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { address, type DiscoveryState, type Hit, type Link, type Site } from "./useDiscovery.js";
import "./impactMap.css";

type Filter = "All links" | "Callers" | "Calls" | "Tests";
const types: Filter[] = ["All links", "Callers", "Calls", "Tests"];

function category(link: Link): Filter {
  if (link.relation === "possible test") return "Tests";
  return link.relation === "calls" ? "Calls" : "Callers";
}

interface Actions {
  open: (site: Site) => void;
  explore: (site: Site) => void;
  unsaved: (path: string) => boolean;
  busy: boolean;
}

function Connections({ items, incoming }: { items: Link[]; incoming: boolean }) {
  return <svg className="impact-arcs" aria-hidden viewBox="0 0 100 100" preserveAspectRatio="none">
    {items.map((edge, i) => {
      const y = (i + 0.5) * 100 / items.length;
      const [start, end] = incoming ? [y, 50] : [50, y];
      return <path key={i} d={`M0,${start} C48,${start} 52,${end} 100,${end}`}
        data-test={category(edge) === "Tests"} strokeDasharray={edge.via ? "4 3" : undefined} vectorEffect="non-scaling-stroke"/>;
    })}
  </svg>;
}

function Node({ edge, open, explore, unsaved, busy }: Actions & { edge: Link }) {
  const { site, relation, evidence, via } = edge;
  const detail = relation + (via ? " via " + via : "");
  const incoming = relation !== "calls";
  return <article className="impact-node" data-test={category(edge) === "Tests"}>
    <div className="impact-kind" title={detail + " · " + evidence}>
      {category(edge) === "Tests" && <TestTube2 size={12} aria-hidden/>}
      <small>{detail}</small>
      {unsaved(site.path) && <em>Unsaved</em>}
    </div>
    <button type="button" className="impact-site" onClick={() => open(site)}
      aria-label={"Open " + site.name + " at " + address(site)} title={address(site) + " · " + evidence}>
      <span><bdi>{site.name}</bdi><small>{address(site)}</small></span>
      <ArrowUpRight size={14} aria-hidden/>
    </button>
    <button type="button" className="impact-explore" disabled={busy}
      aria-label={"Explore definition of " + site.name} onClick={() => explore(site)}>
      <Expand size={13} aria-hidden/> Explore {incoming ? "definition" : "calls"}
    </button>
  </article>;
}

function Lane(props: Actions & { items: Link[]; incoming: boolean }) {
  const { items, incoming } = props;
  if (!items.length) return null;
  return <div className="impact-lane" data-incoming={incoming} role="group"
    aria-label={incoming ? "Incoming links" : "Outgoing links"}>
    <Connections items={items} incoming={incoming}/>
    {items.map((link, i) => <Node key={i} edge={link} {...props}/>)}
    <ArrowDown size={18} aria-hidden className="impact-direction-narrow"/>
    <ArrowRight size={15} aria-hidden className="impact-direction"/>
  </div>;
}

function Centre({ site, actions }: { site: Site; actions: Actions }) {
  const focus = useRef<HTMLButtonElement>(null);
  useEffect(() => { focus.current?.focus(); }, []);
  return <div className="impact-focus">
    <div className="impact-kind">
      <Workflow size={14} aria-hidden/>
      <small>{site.kind}</small>
      {actions.unsaved(site.path) && <em>Unsaved</em>}
    </div>
    <h3>{site.name}</h3>
    <button type="button" className="source-link" title={address(site)} ref={focus}
      aria-label={"Open definition of " + site.name} onClick={() => actions.open(site)}>
      <ArrowUpRight size={14} aria-hidden/><bdi>{address(site)}</bdi>
    </button>
  </div>;
}

function Map({ hit, actions }: { hit: Hit; actions: Actions }) {
  const [filter, choose] = useState<Filter>("All links");
  const [kind, restrict] = useState("");
  const kinds = Array.from(new Set(hit.links.map(link => link.site.kind))).sort();
  const matches = hit.links.filter(link => !kind || link.site.kind === kind);
  const count = (type: Filter) => matches.filter(link => type === "All links" || category(link) === type).length;
  const visible = matches.filter(link => filter === "All links" || category(link) === filter);
  const incoming = visible.filter(link => link.relation !== "calls");
  const outgoing = visible.filter(link => link.relation === "calls");
  return <>
    {!!hit.links.length && <div className="impact-filters" role="group" aria-label="Filter relationships">
      {types.map(type => <button type="button" key={type} aria-pressed={filter === type} onClick={() => choose(type)}>
        {type} <span>{count(type)}</span>
      </button>)}
      {kinds.length > 1 && <select aria-label="Symbol kind" value={kind} onChange={event => restrict(event.target.value)}>
        <option value="">All kinds</option>
        {kinds.map(item => <option key={item}>{item}</option>)}
      </select>}
    </div>}
    <div className="impact-scroll">
      <div className="impact-flow" data-left={!!incoming.length} data-right={!!outgoing.length}>
        <Lane items={incoming} incoming {...actions}/>
        <Centre site={hit.site} actions={actions}/>
        <Lane items={outgoing} incoming={false} {...actions}/>
      </div>
      {!visible.length && <p>{hit.links.length ? "No links match these filters." : "No matching calls in this scan."}</p>}
    </div>
    <small className="impact-key">
      Inferred calls · Dashed lines show two steps. Test links suggest where to look for coverage.
      {hit.more_links && " Only the first matching links are shown."}
    </small>
  </>;
}

export function ImpactMap({ scan, hit, open }: { scan: DiscoveryState; hit: Hit; open: Actions["open"] }) {
  const { trail, task } = scan;
  const actions = {
    open, explore: scan.follow, busy: !!task.busy,
    unsaved: (path: string) => !!scan.data?.scan.buffer_paths?.includes(path),
  };
  return <section className="impact-map" aria-label="Impact map">
    <header>
      <button type="button" onClick={() => scan.showMap(false)}><ListTree size={15}/>Results</button>
      <strong>Impact map</strong>
      <button type="button" disabled={trail.active < 1} aria-label="Previous definition" title="Previous definition"
        onClick={() => scan.step(-1)}><ArrowLeft size={15}/></button>
      <button type="button" disabled={trail.active + 1 >= trail.history.length} aria-label="Next definition" title="Next definition"
        onClick={() => scan.step(1)}><ArrowRight size={15}/></button>
    </header>
    <Map key={JSON.stringify([hit.site.path, hit.site.name, hit.site.line, trail.active])} hit={hit} actions={actions}/>
  </section>;
}
