import { useState } from "react";
import { BookOpen, FileCode2, Layers3 } from "lucide-react";
import { canSendBody, openApiOperations, persist, readCollection, saveable, type Draft, type Entry } from "./apiRequests.js";

interface Props {
  repository: string | null;
  draft: Draft;
  load: (request: Draft) => void;
}

function message(error: unknown) {
  return error instanceof Error ? error.message : String(error);
}

function restore(key: string) {
  try { return { records: readCollection(key), error: "" }; }
  catch (error) { return { records: [], error: message(error) }; }
}

function useCollection(key: string) {
  const [store, set] = useState(() => restore(key));
  const [error, fail] = useState("");
  function update(records: Entry[]) {
    if (store.error) return false;
    try {
      const current = readCollection(key);
      if (JSON.stringify(current) !== JSON.stringify(store.records)) throw Error("Collection changed in another window. Reload it first.");
      persist(key, records);
      set({ records, error: "" });
      fail("");
      return true;
    } catch (error) { fail(message(error)); return false; }
  }
  return { ...store, update, issue: error, reload: () => { set(restore(key)); fail(""); } };
}

function OpenApi({ load }: Pick<Props, "load">) {
  const [text, edit] = useState("");
  const [entries, list] = useState<Entry[]>([]);
  const [error, fail] = useState("");
  function parse() {
    try {
      list(openApiOperations(text));
      fail("");
    } catch (error) { fail(message(error)); }
  }
  return <details>
    <summary><FileCode2 size={13}/> OpenAPI 3</summary>
    <p>Paste JSON to choose an operation. Enter BASE_URL and any path or required query variables in your environment. External references stay offline.</p>
    <textarea rows={3} aria-label="OpenAPI document" placeholder='{"openapi":"3.1.0","paths":{…}}'
      value={text} spellCheck={false} autoComplete="off"
      onChange={e => { edit(e.target.value); list([]); fail(""); }}/>
    <div className="data-row">
      <button type="button" disabled={!text.trim()} onClick={parse}>Read operations</button>
      {entries.length > 0 && <small>{entries.length} operations</small>}
    </div>
    {error && <p role="alert">{error}</p>}
    {entries.length > 0 && <select aria-label="OpenAPI operation" value="" onChange={e => {
      if (e.target.value) load(entries[Number(e.target.value)].request);
    }}>
      <option value="">Load operation into editor…</option>
      {entries.map((entry, i) => <option key={entry.name} value={i}>{entry.name}</option>)}
    </select>}
  </details>;
}

function Collection({ repository, draft, load }: Props) {
  const key = "codypendent.requests." + JSON.stringify(repository);
  const store = useCollection(key);
  const [group, setGroup] = useState("Personal");
  const [name, change] = useState("");
  const [include, setInclude] = useState(false);
  const [review, stage] = useState<Entry>();
  const [error, fail] = useState("");
  const [remove, confirm] = useState<Entry>();
  const [filter, search] = useState("");
  const groups = Array.from(new Set(store.records.map(entry => entry.group)));
  const same = (entry: Entry) => entry.group === review?.group && entry.name === review.name;
  const replace = store.records.some(same);
  function prepare() {
    fail("");
    try { stage(saveable({ group, name, request: draft }, include)); }
    catch (error) { fail(message(error)); }
  }
  function save() {
    if (!review) return;
    if (store.update([review, ...store.records.filter(entry => !same(entry))])) {
      stage(undefined);
      setInclude(false);
      search("");
    }
  }
  function open(entry: Entry) {
    change(entry.name);
    setGroup(entry.group);
    setInclude(false);
    fail("");
    load(entry.request);
  }
  return <details>
    <summary><BookOpen size={13}/> Collections · {store.records.length}</summary>
    <div className="data-row">
      <input type="search" aria-label="Filter requests" placeholder="Filter requests" value={filter} onChange={e => search(e.target.value)}/>
      <button type="button" onClick={() => { store.reload(); confirm(undefined); stage(undefined); }}>Reload</button>
    </div>
    {store.error && <p role="alert">{store.error}</p>}
    {store.issue && <p role="alert">{store.issue}</p>}
    <div className="api-entries">
      {store.records.filter(entry => (entry.group + " " + entry.name).toLowerCase().includes(filter.toLowerCase())).map(entry =>
        <div className="data-row" key={JSON.stringify([entry.group, entry.name])}>
          <button type="button" disabled={!!review} onClick={() => open(entry)}>
            <small>{entry.group}</small> {entry.name}
          </button>
          {remove === entry ? <>
            <button type="button" onClick={() => confirm(undefined)}>Cancel</button>
            <button type="button" onClick={() => {
              if (store.update(store.records.filter(item => item !== entry))) confirm(undefined);
            }}>Confirm removal</button>
          </> : <button type="button" disabled={!!review} aria-label={"Remove " + entry.name} onClick={() => confirm(entry)}>Remove</button>}
        </div>)}
    </div>
    <fieldset disabled={!!store.error || !!review}>
      <div className="data-row">
        <input list="api-groups" aria-label="Collection name" value={group} maxLength={64} placeholder="Collection" onChange={e => setGroup(e.target.value)}/>
        <datalist id="api-groups">{groups.map(item => <option key={item}>{item}</option>)}</datalist>
        <input aria-label="Request name" value={name} maxLength={120} placeholder="Request name" onChange={e => change(e.target.value)}/>
      </div>
      {canSendBody(draft) && <label><input type="checkbox" checked={include} onChange={e => setInclude(e.target.checked)}/>
        Include body{draft.graph && " and GraphQL variables"} in plain text</label>}
      <p>Templates are stored locally for this project. Put private values in environment variables.</p>
      <button type="button" disabled={!draft.url.trim()} onClick={prepare}>Review save</button>
    </fieldset>
    {error && <p role="alert">{error}</p>}
    {review && <div role="group" aria-label="Review saved template">
      <p>These exact values will be saved in plain text. Remove any credentials before saving.</p>
      <pre>{JSON.stringify(review, null, 2)}</pre>
      <div className="data-row">
        <button type="button" onClick={() => stage(undefined)}>Cancel</button>
        <button type="button" onClick={save}>{replace ? "Replace saved request" : "Save request"}</button>
      </div>
    </div>}
  </details>;
}

export function RequestLibrary(props: Props) {
  return <div className="api-library">
    <Collection {...props}/>
    <OpenApi load={props.load}/>
  </div>;
}

interface Profile { name: string; text: string }
export function useEnvironments() {
  const [profiles, set] = useState<Profile[]>([{ name: "Default", text: "" }]);
  const [selected, choose] = useState(0);
  const [name, edit] = useState("");
  const profile = profiles[selected];
  function create() {
    set([...profiles, { name: name.trim(), text: "" }]);
    choose(profiles.length);
    edit("");
  }
  function remove() {
    set(profiles.filter((_, i) => i !== selected));
    choose(0);
  }
  const panel = <details className="api-environment">
    <summary><Layers3 size={13}/> Environment · {profile.name}</summary>
    <div className="data-row">
      <select aria-label="Active environment" value={selected} onChange={e => choose(Number(e.target.value))}>
        {profiles.map((p, i) => <option value={i} key={p.name}>{p.name}</option>)}
      </select>
      {!!selected && <button type="button" onClick={remove}>Remove environment</button>}
    </div>
    <div className="data-row">
      <input aria-label="New environment name" value={name} maxLength={48} placeholder="Name" onChange={e => edit(e.target.value)}/>
      <button type="button" onClick={create}
        disabled={!name.trim() || profiles.some(p => p.name === name.trim())}>Add environment</button>
    </div>
    <p>Use {"{{NAME}}"} in URLs, headers, request bodies and GraphQL variables. Profiles stay in memory until Clear all or closing this panel.</p>
    <textarea aria-label="Environment variables" value={profile.text} rows={4} spellCheck={false}
      autoComplete="off" placeholder={"BASE_URL=http://localhost:3000\nid=42"}
      onChange={e => set(profiles.map((p, i) => i === selected ? { ...p, text: e.target.value } : p))}/>
  </details>;
  return { panel, text: profile.text };
}
